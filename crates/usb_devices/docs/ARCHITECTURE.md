# USB Devices 架构设计文档

## 1. 项目概述

### 1.1 项目目标

`crates/usb_devices` 是一个独立的 Rust crate，用于管理 USB Gadget 设备的配置和操作。本次重构全面引入了 `usb-gadget` crate，废弃了原有的手动 ConfigFS 文件读写逻辑。

核心目标包括：

- **精准的设备支持（当前阶段）**：设备清单与映射见 **§3.2**；UVC / UAC1 边界及实现约定见 **§3.3** 各子节。**UAC1** 由**单独进程**实现协议与数据面，**`usb_devices` 统一管理该进程**；**UVC 暂不实现**。
- **动态使能**：支持在运行时动态加载/卸载虚拟设备组合。
- **基础信息可变**：支持动态修改 Vendor ID、Product ID 等 USB 基础信息。
- **状态安全与消息机制**：通过带回执的阻塞式消息机制与上层业务协同，确保设备变更时的 IO 安全；同时提供非阻塞的 USB 生命周期状态报告。

**架构原则（与 arkkvm 业务迁移对齐）**：

1. **IO 边界**：所有直接操作字符设备（如 `/dev/hidg*`）、以及对本 crate 负责的 ConfigFS/sysfs 路径（如各 `mass_storage.*` 的 `lun.*/file` 等）的读写，**仅允许**发生在各 `xxxDevice` 实现内部。`rekvm` 等业务层**不得**自行打开上述节点或拼接 gadget 路径操作内核。
2. **访问边界**：业务层对 USB 子系统的使用，**统一**通过 `UsbDeviceManager`（见 `src/manager.rs`）暴露的 API；需要发送报告、挂载镜像、控制 UAC 进程等操作时，仅能通过 Manager 获取的 **`Arc<...Controller>`**（代码中可能与 `*Handle` 命名并存，本文统称 **Controller**）进行**无 sysfs 细节的**派发。禁止在 crate 外旁路构造 `xxxDevice`。
3. **生命周期边界**：Gadget 的 Unbind / Rebuild / Bind、UDC 状态监听、`DeviceSwitches` 与 `UsbBaseInfo` 的权威副本均由 **Manager** 维护；各 `xxxDevice` 在 `UsbEventHandler` 回调中与 Manager 协同释放与恢复 IO。
4. **设备 IO 线程模型**：凡直接操作本设备相关 **字符设备、sysfs/ConfigFS 文件** 的读写（含 `open`/`read`/`write`/`close`），**必须**在 **该 `xxxDevice` 独有的单一工作线程**内执行；**文件句柄（或等效 fd）仅允许由该工作线程长期持有与关闭**，禁止多线程/多 `tokio` 任务同时持有或并发读写同一 fd。Controller、Manager、`UsbEventHandler` 所在上下文**只**通过 **channel** 向该线程投递命令或同步点（如 `PrepareChange` 完成后再由工作线程执行 `close`），避免操作冲突与数据竞争。
5. **与主业务进程跨进程通信**：凡需与 rekvm（主业务进程）跨进程交换控制/状态消息（如侧车进程、UAC1 独立进程与 rekvm 之间），**统一采用 Protobuf 定义消息 + Zenoh 传输**；约定见 **§2.6**。rekvm 与 `usb_devices` **同进程**链入时，仍以 `Controller` / `UsbEventHandler` 等 **Rust API** 为主，不强制走 Zenoh。

> **目标架构与当前实现**：下文描述的 `xxxDevice`、双 HID / 双 UMS 独立实例、**UAC1 独立进程由 `usb_devices` 管理**等，为 crate 演进的**目标形态**；具体 API 命名与模块拆分以代码为准，若与本文不一致，以实现阶段对齐为准。

---

## 2. 架构设计

### 2.1 分层与术语

```mermaid
flowchart TB
  rekvm[rekvm业务层]
  mgr[UsbDeviceManager]
  hid1[HidDevice_Abs]
  hid0[HidDevice_KbdRel]
  ums0[UmsDevice_MS0]
  ums1[UmsDevice_MS1]
  uac[UacDevice]
  uacproc[UAC独立进程]
  kg[usb-gadget_Builder]
  kern[Kernel_ConfigFS_UDC]

  rekvm -->|"仅API与Controller"| mgr
  mgr --> hid1
  mgr --> hid0
  mgr --> ums0
  mgr --> ums1
  mgr --> uac
  hid1 --> kern
  hid0 --> kern
  ums0 --> kern
  ums1 --> kern
  uac --> uacproc
  uacproc --> kern
  mgr --> kg
  kg --> kern
```

**术语表**：

| 术语 | 含义 |
|------|------|
| **xxxDevice** | 某一类或某一实例虚拟设备的**所有者**：**设备 IO 仅在独立单一工作线程内执行**，本设备相关 **fd 仅由该线程打开、长期持有与关闭**；其余上下文经 **channel** 投递控制命令（与 `PrepareChange`/`ChangeCompleted` 协同）；实现 **`UsbEventHandler`**，参与生命周期事件。 |
| **Controller** | 对业务层暴露的轻量句柄（通常为 `Arc<...>`，可 `Clone`），方法将请求**派发**到对应 Device 的 channel，**不**泄露 ConfigFS 路径或内部状态机细节。代码中若命名为 `HidHandle`、`UmsHandle` 等，语义上即 Controller。 |
| **UsbDeviceManager** | **唯一聚合点**：使用 `usb-gadget` 构建并绑定 Gadget、维护 `UsbBaseInfo` 与 `DeviceSwitches`、注册并调度事件处理器；在结构性变更前后调用各 Handler；对外提供 `get_*_controller()` 等 API。 |

### 2.2 整体架构

```text
┌─────────────────────────────────────────────────────────────┐
│                    rekvm (上游业务层)                        │
│  - 仅通过 Manager API / Controller 操作 USB 能力             │
│  - 可选：额外注册 UsbEventHandler（产品级门禁、RPC 通知等）   │
└──────────────────────┬───────────────────────▲──────────────┘
          API / Controller          │            │ LifecycleEvent
┌──────────────────────▼─────────────┴──────────┴──────────────┐
│              crates/usb_devices                               │
│  ┌─────────────────────────────────────────────────────────┐ │
│  │              UsbDeviceManager (Gadget 生命周期)            │ │
│  │  - Base Info / Device Switches / bind & UDC               │ │
│  │  - apply_switches / update_base_info 前后协调 Handler      │ │
│  └─────────┬───────────────────────────────────────────────┘ │
│            │                                                    │
│  ┌─────────▼──────────┐  ┌──────────────┐  ┌──────────────────┐ │
│  │ HidDevice ×2      │  │ UmsDevice ×2│  │ UacDevice        │ │
│  │ 单线程持 fd + IO │  │ 单线程写 sysfs│  │ 子进程监督线程  │ │
│  │ 实现 UsbEventHandler│  │             │  │ 实现 UsbEventHandler│
│  └─────────┬──────────┘  └──────┬───────┘  └────────┬─────────┘ │
│            │                    │                    │          │
│  ┌─────────▼──────────────────▼────────────────────▼─────────┐ │
│  │              usb-gadget crate (Builder API)              │ │
│  └────────────────────────────┬──────────────────────────────┘ │
└───────────────────────────────┼──────────────────────────────┘
             │ /dev/hidg*        │ /sys/kernel/config/usb_gadget/
┌────────────▼───────────────────▼──────────────────────────────┐
│                       Linux Kernel                            │
└──────────────────────────────────────────────────────────────┘
```

### 2.3 核心机制：动态使能与重构

在 Linux ConfigFS 中，许多属性（如 USB 描述符、LUN 的 `cdrom` 标志）在 Gadget 绑定到 UDC 后是**只读**的。为了实现真正的“动态使能”，我们必须执行“全停重构”。

**触发重构的场景**：

- 修改 USB 基础信息（VID、PID 等）。
- 启用/禁用某个虚拟设备（如打开/关闭麦克风功能组合）。
- 切换 Mass Storage 0 的模式（CD-ROM ↔ Disk）。

*注：仅挂载/卸载镜像文件（在**不**改变需重构属性的前提下，向对应 `UmsDevice` 所负责的 `lun.*/file` 写入路径）通常不需要重构整个 Gadget，可在 Device 内部通过 channel 执行动态写入；具体以各 LUN 的 ConfigFS 语义为准。*

### 2.4 消息通知与生命周期机制 (核心安全保障)

为了防止在底层执行 Unbind/Rebuild 时，上层业务或 Device 内仍在读写已失效句柄导致内核崩溃或 IO 错误，我们设计了**双通道消息机制**：

#### 1. 阻塞式变更请求 (Blocking Request)

当 `UsbDeviceManager` 准备执行结构性变更时，必须先向已注册的 `UsbEventHandler` 发送 `ChangeRequest`，并**挂起等待**回执 (`ChangeResponse`)。

- **各 `xxxDevice`**：在 `on_change_request(PrepareChange)` 中**必须**与工作线程协同：停止 IO 循环、由**持有 fd 的单一工作线程**执行 `close`（或经 channel 令其关闭并确认），然后返回 `Proceed`；若本设备暂不可释放，返回 `Reject(reason)`。**不得**在非工作线程上直接关闭由工作线程打开的句柄（除非已建立明确 happens-before）。
- **业务层额外 Handler**（若注册）：可用于全局策略（例如固件升级中禁止重构）；同样返回 `Proceed` 或 `Reject`。
- **Manager**：仅当**所有** Handler 均返回 `Proceed` 后，才执行 `Unbind -> Drop -> Rebuild -> Bind`；任一 `Reject` 将导致本次变更失败并将原因透出（如 `UsbError::ChangeRejected`）。

#### 2. 非阻塞式生命周期报告 (Non-blocking Report)

用于单向广播，**不**等待处理结果。

- **变更完成**：重构并 Bind 成功后派发 `LifecycleEvent::ChangeCompleted`。各 `xxxDevice` 与业务层可据此在合适时机重新打开句柄、恢复 IO。
- **UDC 状态**：通过 `LifecycleEvent::UdcStateChanged` 等上报，供 UI 或业务使用。

#### 3. UDC `state` 监听（以 `UdcStateWatch` 实现为准）

本仓库的**权威实现**为 [`src/system/udc_state_watch.rs`](../src/system/udc_state_watch.rs) 中的 **`UdcStateWatch`**，由 `UsbDeviceManager::start_udc_watch` 在初始化时启动。下文描述与代码常量、控制流一致；若后续改动监听逻辑，应同步更新本节。

**结论先说清楚**：

- `usb-gadget` 提供的 `usb_gadget::Udc::state()` **只负责“读当前值”**（底层读 `/sys/class/udc/<name>/state`），**不包含**“何时变化”的订阅 API。
- **策略**：以 **inotify 监视 `state` 伪文件**为主（独立 OS 线程，`UdcStateWatch`）；在 Manager 的 tokio 接收协程中，用 **`select!` 合并 inotify 事件与 1s 定时器**，定时器分支通过 **`tokio::fs::read_to_string`** 读 live sysfs 作为 **漏报兜底**；inotify 与 poll 两路统一经 **`report_udc_state_if_changed`** 处理，协程内 **`last_state` 本地缓存去重**，仅状态实际变化时更新 `udc_state_cache` 并派发 `UdcStateChanged`。
- **`wait_for_udc_recovered`**（gadget unbind 后等待 `not attached`）仍为独立的 100ms 同步轮询，不走 lifecycle 订阅，与上述 1s 兜底职责分离。

**`UdcStateWatch` 行为摘要**：

| 项目 | 实现说明 |
|------|----------|
| 监视路径 | **`/sys/class/udc/<udc_name>/state` 文件本身**（`PathBuf::from("/sys/class/udc").join(name).join("state")`），不是父目录。 |
| `WatchMask` | `MODIFY \| ATTRIB \| CLOSE_WRITE`（合并 sysfs 上常见的更新方式）。 |
| 执行模型 | 使用 `std::thread::Builder`，线程名为 `udc-watch-<udc_name>`；`Udc` 在闭包内按值移动进线程。停止通过 `Arc<AtomicBool>`，`Drop` 时 `join` 该线程。 |
| 启动瞬间 | 线程启动后**先读一次** `udc.state()` 并调用 `on_state`（**初始状态上报**），再进入事件循环。 |
| Debounce | 当 `read_events` 返回**非空**事件批次后，`thread::sleep(5ms)` 再读 `udc.state()`，用于合并 sysfs 连续抖动。常量：`DEBOUNCE_MS = 5`。 |
| 空批次 / 读阻塞 | 若本批 `events.count() == 0`，或 `read_events` 返回 `WouldBlock`，则 `thread::sleep(100ms)` 再继续循环。常量：`EVENT_SLEEP_INTERVAL_MS = 100`。这是 inotify 读路径上的退让，**不是**对 UDC 状态的定时轮询。 |
| 读路径 | 一律通过传入的 `usb_gadget::Udc::state()`，得到 `usb_gadget::UdcState`，**不**手写解析 `state` 文件内容。 |
| 错误 | `init` / `add watch` / `spawn` 失败返回 `UsbError::UDCError`；循环中读状态失败、inotify 读失败等通过 **`on_error` 回调**上报字符串；`on_error` 内 sleep 100ms 后继续，不退出线程（由 `stop` 控制退出）。 |

**与 `UsbDeviceManager` 的衔接**：

- `UdcStateWatch` 通过 mpsc 将 inotify 触发的状态送入 Manager 的 tokio 协程；协程内 `select!` 另有一路 **1s poll**（[`udc.rs`](../src/udc.rs) 的 `read_udc_state_sysfs`）。
- 映射成功且与协程内 `last_state` **不同**时，更新 `udc_state_cache` 并向所有已注册 `UsbLifecycleHandler` 派发 `LifecycleEvent::UdcStateChanged`；无法映射的 `UdcState` 则派发 `LifecycleEvent::Warning`。
- **去重**：inotify 重复触发或 poll 与 inotify 读到同一状态时，因 `last_state` 比较而 **只上报一次**。

**与 gadget / UDC 生命周期的关系**：

- UDC 名来自与管理器相同的 `Udc` 实例（如 `default_udc()`）；`/sys/class/udc/<name>/state` 在 **未绑定 composite gadget** 时通常仍存在，监听线程与 **管理器进程** 对齐，**不**依赖当前是否已 `bind`。
- 无 gadget 时仍应能反映链路/枚举相关状态变化（具体以 BSP 为准）。

**BSP 验证要求（必须）**：

- sysfs 伪文件对 inotify 的行为因内核/驱动而异：须在 **RV1106 + PHX152** 上做矩阵验证（插拔线、bind/unbind、`configured`/`suspended` 等），确认 inotify 与 1s poll 兜底后 `Udc::state()` / `tokio::fs` 读值一致、无严重漏报。
- 本项目以 **`UdcStateWatch`（inotify）+ Manager 侧 1s poll 兜底** 为实现路径；若仍发现漏报，再评估 inotify 掩码、debounce 或是否改监视父目录等补强。

**与业务枚举对齐**：`usb_gadget::udc::UdcState` 含 `Reconnecting`、`Unauthenticated`、`Addressed` 等；`manager` 中 `map_udc_state` 将已知值映射到 `events::UdcState`，未知变体走 `Warning`；扩展 BSP 时应同步扩展映射或 `events::UdcState`。

### 2.5 `UsbEventHandler` 与多 `xxxDevice` 编排

- **每个 `xxxDevice` 均实现 `UsbEventHandler`**（定义见 `src/events.rs`），并在 Manager 侧与业务层可选 Handler **一并注册**。`name()` 在注册集合内需**唯一**，便于日志与排障。
- **编排语义**（与 `apply_switches` / `update_base_info` 一致）：结构性变更前，Manager 对快照中的**每一个** Handler 调用 `on_change_request(PrepareChange)`（实现可选用顺序 await 或受控并发，但须保证**全部** `Proceed` 才进入 Unbind）；变更结束后向所有 Handler 广播 `ChangeCompleted`。
- **职责划分**：Device 级 Handler 负责**与本设备相关的 fd 与 IO 安全**；业务层 Handler 负责**跨设备产品策略**（如全局拒绝重构）。若两者并存，**遍历顺序应在实现中固定并写入代码注释**（例如：先 Device、后业务，或严格按注册顺序），避免依赖未定义顺序。
- **`ChangeCompleted` 之后**：各 `xxxDevice` 根据当前 `DeviceSwitches`、UDC 状态及自身策略，在内部任务中决定是否重新打开节点、是否恢复上报流量等；业务层 Handler 可做 RPC/UI 通知。

### 2.6 与主业务进程（rekvm）的通信

- **跨进程**：与 rekvm 之间的**控制面、状态与事件**（含独立子进程、侧车服务与 rekvm 的交互）**统一采用 [Protocol Buffers](https://protobuf.dev/) 承载消息契约**，经 **[Zenoh](https://zenoh.io/)** 做发布/订阅、queryable 等传输与路由；**不**采用无版本、无 schema 的随意 JSON 或自定义裸 TCP 帧作为对外契约。
- **同进程**：rekvm 内嵌 `usb_devices` 时，仍以 **§1** 中的 `UsbDeviceManager` / `Controller` / `UsbEventHandler` 为边界；**若**某能力拆到独立进程，该进程与 rekvm 的链路边界仍遵循上一条 **Protobuf + Zenoh**。
- **落地**：`.proto` 与 Zenoh 的 `key_expr`、域（zenoh router vs peer）及 QoS 策略在实现仓库中维护，与本 crate 的 Gadget/sysfs 职责解耦。

---

## 3. 核心模块设计

### 3.1 USB 基础信息 (Base Info)

```rust
pub struct UsbBaseInfo {
    pub vendor_id: u16,
    pub product_id: u16,
    pub bcd_device: u16,
    pub bcd_usb: u16,
    pub serial_number: String,
    pub manufacturer: String,
    pub product: String,
    /// 严格模式，默认为 false
    pub strict_mode: bool, 
}
```

### 3.2 支持的虚拟设备与 `xxxDevice` 映射

每个下列条目对应**一个**独立的 `xxxDevice`（单设备 IO 线程持 fd + **channel**）；由 `UsbDeviceManager` 持有，业务仅通过 **Controller** 访问。

| 设备能力（主机视角） | `xxxDevice` 角色 | 说明 |
|---------------------|------------------|------|
| Boot 键盘 | **HidKbDevice** | 对应 `hid.usb0` 纯键盘功能实例；write 线程 + LED read 线程持独立 fd。 |
| 绝对坐标鼠标 | **HidAbsDevice** | 对应 `hid.usb1` 绝对鼠标功能实例；**单一设备 IO 线程**持 `/dev/hidg` + channel 控制面。 |
| 相对鼠标 | **HidRelDevice** | 对应 `hid.usb2` 相对鼠标功能实例；**单一设备 IO 线程**持 `/dev/hidg` + channel 控制面。 |
| Mass Storage 0（虚拟 CD/磁盘） | **UmsDevice（MS0）** | 支持动态挂载 ISO/IMG；`cdrom` / 模式在绑定后只读，**切换 CD-ROM ↔ Disk 等需触发 Gadget 全量重构**（见 §2.3）； sysfs 动态写由 **单 IO 线程**执行。 |
| Mass Storage 1（虚拟 U 盘） | **UmsDevice（MS1）** | 普通文件传输用 LUN；与 MS0 **分离**为两个 Device、两套 Controller；**各自单 IO 线程**。 |
| UAC1（虚拟麦克风，仅 Capture） | **UacDevice** | **UAC1 能力在单独进程中实现**；**`usb_devices` 负责该进程的管理**（启停、崩溃恢复、工作状态查询等）。本 crate **不**在内置代码中实现 UAC 协议栈。Gadget 侧 UAC function 与进程启停须一致，细节与 BSP/描述符方案对齐（见 **§3.3.4**）。 |
| UVC（虚拟摄像头） | **本阶段不提供** | **暂不实现**：不添加 UVC Gadget function，不集成/不启动 `uvc-gadget` 等配套进程。从 `arkkvm` 迁移时，配置中的 Camera 开关可暂保留为产品层占位，**本 crate 不实现、不消费**该能力（见 **§3.3.5**）。 |
| USB 网卡（NCM / RNDIS） | **NetworkAdapterHandle** | ConfigFS `ncm.*` 或 `rndis.*`（按 `adapter_type`）；启停走 `DeviceSwitches.network_adapter{enable,adapter_type}`（互斥）。板端 L3 经 `UsbDeviceInfo.network_adapter_l3`；公共 DHCP 经 `/oem/usr/bin/arkkvm-network-adapter-udhcpd.sh`（源：`shell/arkkvm-network-adapter-udhcpd.sh`）。`enable=false` 停 DHCP。RNDIS 在 UDC bind 前写入 function 级 MS OS `compatible_id=RNDIS` / `sub_compatible_id=5162001`（Win10 免驱）；NCM 不写。**不做** NAT / eth 互通。实现：`devices/network/{ncm,rndis,adapter_l3,dhcp}.rs`。 |

**BSP**：NCM 须 `CONFIG_USB_CONFIGFS_NCM`；RNDIS 须 **`CONFIG_USB_CONFIGFS_RNDIS`**（select `USB_F_RNDIS` + `USB_U_ETHER`）。

### 3.3 设备能力边界与实现约定

#### 3.3.1 设备 IO 与句柄（各 Device 必须遵守）

- **fd 专属 IO 线程**：每个 `File`/fd 的 `open` / `read` / `write` / `close` 生命周期由**唯一**长期存活的 IO 线程持有；一个 `xxxDevice` 可有多个 IO 线程（如 HidKb 的 write 线程与 LED read 线程），但**不得**跨线程共享同一句柄。
- **句柄唯一所有者**：该 fd 相关的 `File`、原始 fd、或需顺序访问的 sysfs 路径句柄，**仅在其专属线程内**操作；其他线程（含多个 `tokio::spawn` 任务）**不得**并发访问同一句柄。
- **控制面**：`Controller`、`tokio` runtime、`UsbEventHandler` 回调侧**只**向 IO 线程发 **channel 消息**（命令 + 必要时 oneshot 回执）；**禁止**在异步任务内直接 `write!(hidg, ...)` 等旁路。
- **与 `UdcStateWatch` 区分**：UDC 监听为系统级独立线程（§2.4）；各 `xxxDevice` 仍各自保有**自己的**设备 IO 线程，二者职责分离。

#### 3.3.2 HID：三个 `HidDevice`（按 Gadget 功能实例划分）

| 实例 | 协议与报文概要 | Controller 职责 |
|------|----------------|-----------------|
| **HidKb（键盘）** | Protocol: 1, Subclass: 1, Report Length: 8；无 Report ID | `keyboard_report()`；LED 回读在 LED 读线程。 |
| **HidAbs（绝对鼠标）** | Protocol: 2, Subclass: 0, Report Length: 6 | `abs_mouse_report()` / `abs_mouse_wheel()`。 |
| **HidRel（相对鼠标）** | Protocol: 2, Subclass: 0, Report Length: 5；Report ID 1 | `rel_mouse_report()`。 |

**内部实现要点**：

- **控制面**：经 channel 向各 IO 线程投递「发送报告」「Open/Stop」等命令。
- **数据面**：HidKb 的 `write` 仅在写线程、`read`（LED）仅在 LED 读线程；HidAbs/HidRel 各持独立 fd，天然串行。
- **生命周期**：`PrepareChange` / `ChangeCompleted` 与各 IO 线程通过 channel 约定 `close`、再 `open`；句柄不离开其专属线程。

#### 3.3.3 Mass Storage：两个 `UmsDevice`

| 实例 | 属性与行为 | 与重构关系 |
|------|------------|------------|
| **UmsDevice（MS0）** | 动态属性 `cdrom`、`ro`；支持 ISO/IMG 挂载 | 修改 `cdrom`（CD-ROM ↔ Disk）等需 **§2.3 全量重构**；**仅**更新 `lun.*/file` 指向时，由**该 Device 的单一工作线程**执行 sysfs 写入（经 channel 触发）。 |
| **UmsDevice（MS1）** | 固定倾向 `cdrom=0, ro=0, removable=1`（以实际 gadget 模板为准） | 挂载/卸载镜像以**动态写 `file`** 为主，同样**仅在工作线程**写 sysfs；若属性变更需重构，则走 Manager 统一流程。 |

**对外**：Manager 分别暴露两个 Controller（如 `ums_ms0_controller()` / `ums_ms1_controller()`），各自仅向对应 channel 发命令；**每个 UmsDevice 自有工作线程与句柄**，避免 MS0/MS1 或与其他 Device 交叉写 fd。

#### 3.3.4 UAC1：`UacDevice`（独立进程 + 本 crate 管理）

仅 Capture 的虚拟麦克风：**协议与数据面**在 **ArkKVM 体系内的独立进程**（单独二进制；路径、argv、工作目录、环境变量等由配置或构造期注入）中实现；**`usb_devices` 不实现 UAC 协议栈**，通过 **`UacDevice`**（由 `UsbDeviceManager` 持有）对该进程做 **统一管理**：启停、退出/崩溃与可选重启、就绪与健康状态、向 Manager/业务上报进程态；对外经 Manager 提供 **Controller**（启停与查询等）。该进程与 rekvm 若**跨进程**交换业务指令或流控，与 **§2.6** 的 **Protobuf + Zenoh** 约定一致。

**与 Gadget**：是否在主机枚举中呈现 UAC 端点由 Manager 构建的描述符决定；**进程启停必须与 `DeviceSwitches` 中麦克风等开关及 `PrepareChange` / `ChangeCompleted` 对齐**。描述符中移除 UAC function 时，**不得**出现「进程仍在跑但 Gadget 已无对应端点」或反向不一致；与 BSP、ConfigFS-only / FunctionFS 等方案在实现中固化。

**线程模型**：`fork`/`waitpid`、管道等阻塞与顺序敏感操作**集中在 `UacDevice` 的专用工作线程**（或等价的单顺序执行模型），与 Controller 之间**仅经 channel**；遵守 **§3.3.1** 的「单线程持有本 Device 侧句柄/管道」原则（对象为子进程与管道，而非 `hidg` 类字符设备）。

**进程状态机（供实现对齐）**：`Stopped` / `Starting` / `Running` / `Failed(reason)`（就绪条件实现待定：如 unix socket、日志、pidfile 等）；`Failed` 时可经 `LifecycleEvent::Warning` 等上报。

#### 3.3.5 UVC（暂不实现）

本里程碑 **不提供 UVC**：无相关 Gadget 组合、无本仓库内的 UVC 用户态组件。架构上可预留扩展位；文档默认 **不涉及** UVC 代码路径。若未来引入，应单独 `UvcDevice`（或等价名）并单独评估与 Manager 的 `PrepareChange` 协作；**不与** `UacDevice`、HID、UMS 共享进程模型。

---

## 4. 单核优化与并发模型

针对 RV1106 等单核平台：

1. **Runtime**：使用 `tokio` 的 `current_thread` flavor。
2. **每 `xxxDevice` 一个设备 IO 工作线程**：凡本设备字符设备 / sysfs 的实际读写，**只**在该线程内执行；**fd 仅由该线程长期持有**；Controller 与 `tokio` 任务**仅**经 channel 通信。避免「多 spawn 任务共用一个 `File`」或「异步 runtime 上直接 `write` hidg」。
3. **阻塞调用**：对 sysfs 的同步读写、`waitpid`、子进程管道等**不得**长时间占用 `tokio` 异步调度器；应使用 **`spawn_blocking`** 或专用 blocking 线程。UDC 状态监听已由 **`UdcStateWatch` 独立线程**承担（§2.4），勿再在业务 runtime 上阻塞读 inotify。
4. **文件句柄**：在运行期内，**打开—使用—关闭** 均发生在 **§3.3.1 规定的同一设备 IO 工作线程**；`PrepareChange` 时在该线程路径上关闭；`ChangeCompleted` 后由同一线程按策略重新 `open`。若 `UsbEventHandler` 在异步上下文触发停写，仅通过 channel 请求工作线程执行 `close`，避免跨线程双重 `close` 或未定义竞争。

---

## 5. 从 arkkvm 迁移（职责对照）

`arkkvm` 历史实现主要分布在 `arkkvm/src/hardware/usb/`（如 `mod.rs` 中的 `UsbManager`、`init_usb_manager`、UDC 轮询、`gadget`、`hid`、`storage`、`mic` 等）。迁移到 `crates/usb_devices` 后，职责按下表收敛：

| 原 arkkvm 侧概念 | 迁移后归属 |
|------------------|------------|
| 全局 `UsbManager` + ConfigFS 手写树 / 轮询 UDC | **`UsbDeviceManager`** + `usb-gadget`；UDC 状态以 **inotify** 为主（§2.4），不再依赖业务进程内固定周期轮询。 |
| `Hid` 直接打开 `/dev/hidg*` 发报告 | 两个 **`HidDevice`**，各 **单设备 IO 线程**持 fd + **Controller** 仅走 channel；业务代码不碰 fd。 |
| `storage` 等直接写 LUN `file` / 触发整机构建 | 两个 **`UmsDevice`**，各 **单 IO 线程**写 sysfs + **Controller**；需重构经 Manager `apply_switches`（或等价 API）。 |
| `mic` 或 UAC1 相关逻辑 | **独立进程**承载协议与数据面；**`usb_devices` 通过 `UacDevice` 统一管理**该进程；Gadget 开关与进程启停对齐。 |
| 业务需感知 USB 连接、重构完成 | 实现 **`UsbEventHandler`**（可保留在 rekvm：RPC、LED UI、全局拒绝重构等），与各 Device 的 Handler **共同参与** `PrepareChange` / `ChangeCompleted` / `UdcStateChanged`。 |

业务层**不再**直接管理 `UsbGadget` 目录树；凡涉及 Gadget 组合与绑定，一律通过 Manager。
