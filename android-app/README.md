# Android 监控客户端 1.0.2

Kotlin + Jetpack Compose 原生客户端，提供实时监控、PCM 音频、录像回放和智能分析。所有服务器请求使用 HTTPS 与项目 CA，保留证书验证。

[下载 1.0.2 正式版](https://github.com/syczk301/Monitor/releases/download/1.0.2/monitor-android-1.0.2-release.apk) · [发布说明](https://github.com/syczk301/Monitor/releases/tag/1.0.2)

## 1.0.2 优先使用系统 Tailscale

开启网络自适应后，手机在 Wi-Fi 和移动网络下都会优先验证系统 Tailscale 线路。验证失败时可继续使用可达的局域网线路。设置页显示当前线路和地址，使用系统 Tailscale 时会标明备用局域网地址。

请覆盖安装以保留连接配置。通用版不含私人配对信息。首次使用时，请打开 Tailscale 和 DNS，在局域网成功连接一次电脑，客户端会从 HTTPS 响应中学习同一台电脑的 Tailscale 域名。

## 1.0.1 系统 Tailscale 与升级兼容

已配对手机可直接使用系统 Tailscale。保持手机端 Tailscale 在线并启用 DNS，应用会使用系统 VPN 解析已保存的电脑域名。专用包还可使用本机保存的 Tailscale 地址。手机切换到移动网络时会自动验证远程线路，回到 Wi-Fi 后优先验证局域网。

从 1.0.0 升级时请覆盖安装并保留应用数据。旧 4.x 版本需手动下载 APK 覆盖安装。通用包不预置个人地址、证书指纹或网络 ID，首次安装需连接自己的电脑。

## 1.0.0 智能分析与网络自适应

本次与 Windows 端同步重置显示版本。旧版首次升级需手动覆盖安装。新系列使用 `monitor-android-版本号-release.apk` 区分重置前的发布包，内部版本码为 1,000,000 + 主版本 × 10,000 + 次版本 × 100 + 补丁版本。

专用包位于 `dist/private/`，仅供配对手机安装，不要公开发布。使用 Gradle 参数 `-PmonitorPairDir=专用资源目录` 可生成配对包。该目录仅放 `paired-computer.json`，包含电脑名、三个服务地址、网络 ID 和公开证书的 SHA-256 指纹，不含访问码或密码。首次启动自动填入空白配置，局域网使用证书指纹确认电脑身份。更换证书或局域网地址后需刷新配对包。首次远程接入可能需要完成 Tailscale 登录或 ZeroTier 节点授权。

移动网络专用包的配对资源还包含电脑的 `tailscaleIp`。切换到蜂窝网络时，应用通过系统已有的 Tailscale 路由探测配对电脑，核对 HTTPS 域名证书及电脑名称，再切换音视频和 API。回到 Wi-Fi 后优先验证局域网。手机系统 Tailscale 需保持已登录、在线并允许本应用通过。系统线路不可用时尝试内置线路，新节点可能需要授权。此配置不会公开电脑的服务端口。

通用构建产物位于 `dist/monitor-android-1.0.2-release.apk`，同目录提供 SHA-256 校验文件。

- 底栏「智能分析」替换「历史记录」。在采集电脑打开 `https://127.0.0.1:8000/analysis`（按实际端口调整）获取远程访问码。手机仅在当前连接的内存中使用访问码。
- 按日期和人物查看记录，展开查看时间、抓拍和回放。人物管理支持备注、合并、拆分。修改检测模式或删除事件会同步到电脑。回放需先将录像片段下载到手机缓存。
- 「设置」中的网络自适应默认开启。Wi-Fi 和移动网络切换后重连。连续三次网络健康检查失败后尝试同一电脑已配置的 HTTPS 线路，验证电脑名称后保存可用线路。证书错误和 HTTP 4xx 不触发备用线路。首次使用内置网络仍需配置和授权。
- 采集电脑的直接预览持续低帧时请求省流模式，延迟恢复后最早 30 秒试回标准模式。多次降档会延长等待时间。不会改动录像参数。

[下载旧版 4.9.12 APK](https://github.com/syczk301/Monitor/releases/download/4.9.12/monitor-4.9.12-release.apk) · [发布说明](https://github.com/syczk301/Monitor/releases/tag/4.9.12)

## 4.9.12 ZeroTier 接收等待修复

- 用原生 select 就绪等待替换无数据时固定等待 20 ms，保留同一 socket 读、写、关闭的串行保护。
- 同版 lwIP 的 600 ms RTT 对照中，吞吐 3.82 → 14.18 Mbps，TCP 丢段 143 → 0；这不等于真机已经恢复。
- timeout 提示细分连接、TLS 握手、等待视频响应和接收视频阶段，不延长超时或自动回退系统网络。
- 61 项 JVM 单测、6 项 Android 原生测试及播放回归通过。问题手机的 timeout 和 Tailscale 低帧率仍待确认，见 [本轮排查记录](docs/embedded-receive-4912.md)。

## 4.9.11 内置网络原生接口修复

- 修补 ZeroTier JNI 在阻塞网络读写期间持有 Java 数组临界区、偏移写错误操作 JNI 引用的问题，并重建三种架构的原生库。
- ZeroTier 接收改用非阻塞 socket，在没有数据时等待；同一 socket 的读、写、关闭采用短锁，适配其底层 lwIP 的并发约束。
- Tailscale 的 Go socket 逐个绑定当前物理网络，网卡快照仅提供所选接口和回环接口；网络切换后重建底层 UDP socket。
- 播放诊断分别测量原生接收、本地转发、HTTP 字节和完整帧，显示等待阶段与连接结束原因，且只关联当前视频连接。
- 用户反馈 4.9.10 的 HTTP/1.1 隔离仍未改善。本次修复针对查实的原生集成缺陷；问题手机的最终帧率仍需复测。测试范围与结果见 [排查记录](docs/mobile-preview-performance.md)。

## 4.9.10 内置通道候选修复

- 内置 Tailscale / ZeroTier 视频改为独立 HTTP/1.1 连接，系统网络保留原协议协商。
- ZeroTier 原生 TCP 开启 TCP_NODELAY；诊断页增加协议与重连记录。
- 包含 4.9.9 下载重试、续传与手机播放诊断改动。
- 仍需在问题手机确认内置模式帧率，不将单元测试结果当作真机修复证据。

## 4.9.8 预览与交互

- 原画质预览采用接收、解码、绘制分离及最新帧队列，补齐各阶段性能日志。
- 非全屏工具栏 3 秒后自动隐藏，轻点画面恢复；全屏退出按钮同样支持隐藏。
- 修复切换配置时主线程关闭 TLS 连接触发的异常。
- 720p 模拟器实测平均 28.95 FPS；真机 1–2 FPS 尚未复现，需结合实际网络日志排查。详见 [验证记录](docs/mobile-preview-performance.md)。

## 内置 ZeroTier、Tailscale 与应用更新

- 4.9.7 支持网络地址自动适配：电脑端也升级到 4.9.7 后，首次通过任意可用地址连接一次，手机自动学习同一电脑的 ZeroTier IP/端口与 Tailscale HTTPS 域名。切换网络时带入对应地址，保存后重连；可关闭自动适配保留手动地址。详情见 [自动地址说明](docs/adaptive-network-addresses.md)。
- Tailscale 可以先启动登录，再填写服务器地址；后台地址同步保留正在编辑的内容。

- 设置页可选择 ZeroTier、Tailscale 或系统网络，各自保存服务器地址、用户名和密码。切换选项后点击保存才会生效；旧版配置会自动迁移到原来的连接方式。
- Tailscale 完整内置于 APK，通过 tsnet 用户态协议栈连接，无需另装 Tailscale App，不使用 Android VPN 槽位。
- 首次选择 Tailscale，填写服务器的 HTTPS 地址（例如 `https://电脑名.网络名.ts.net`），保存后点击“登录 Tailscale”，在浏览器完成登录授权。电脑也需加入可互访的 tailnet，并配置 HTTPS 服务及访问权限。
- Tailscale 身份保存在 `noBackupFilesDir/tailscale`，ZeroTier 身份保存在 `noBackupFilesDir/zerotier`。切换连接方式或升级 APK 会保留身份；清除应用数据或重装后需要重新授权。
- 切换会关闭旧连接、退出旧网络、清理连接池，并重新创建监控、视频及音频客户端。Tailscale 节点随切换停止；ZeroTier 退出网络后保留空闲引擎供下次切回使用。旧客户端不能通过新通道继续发送请求。

- 选择 ZeroTier 后，填写网络 ID 和服务器虚拟 IP 的 HTTPS 地址，保存后自动连接。
- 默认网络 ID 为当前监控机器已加入的 `76fc96e4983d7f72`，可修改。没有内置控制器令牌或其他设备的私钥。
- 首次生成独立节点；将设置页的设备节点 ID 在 ZeroTier 后台授权一次，之后打开 App 自动重连，无需打开独立 ZeroTier。
- 身份保存在不参与备份的应用私有目录中。重装或换手机需要重新授权。
- 专用通道只处理配置的服务器 IP 和端口，监控、音频、录像共用它。开启内置连接时，本 App 的进程绑定到非 VPN 的 Wi-Fi / 蜂窝网络，避免原生 ZeroTier UDP 被 FlClash 接管；更新检查与下载单独绑定系统默认网络，可继续通过 FlClash 访问 GitHub。其他手机应用不受影响。
- VPN 若禁止绕过，请在 FlClash 的应用访问控制中排除本 App（`com.monitor.intelligentflow`）；仅添加虚拟 IP 的 DIRECT 规则不能保证 ZeroTier 根服务器与节点 UDP 直连。
- 选择系统网络可使用局域网、外网 HTTPS 或系统 VPN。应用进程结束后内置节点也结束，下次打开恢复所选通道。
- 每次冷启动自动检查更新，设置页可手动检查。按 GitHub 正式版中的 `monitor-VX.Y.Z-release.apk` 识别手机版，跳过 Windows 文件、草稿和预发布，禁止降级。
- 下载显示进度；校验大小、SHA-256、包名、版本和签名后交给 Android 系统确认安装。首次可能需要允许“安装未知应用”。更新请求不携带监控服务器凭据。

## 构建

需要 JDK 17 和 Android SDK 35，沿用原来的发布签名。

```powershell
cd android-app
.\gradlew.bat testDebugUnitTest assembleRelease
.\scripts\Build-AndroidRelease.ps1 -SkipBuild
```

`app/libs/libzt.aar` 来自官方固定源码，包含 ARM64、ARMv7、x86_64，以 NDK r28c 构建并按 16 KB 页对齐。来源和重建步骤见 `app/libs/README.md`，第三方许可随 APK 附在 `assets/third-party/`。

`app/libs/tailscale.aar` 使用固定的 Tailscale 1.104.2 和 Go mobile 版本，包含相同三个架构。Go 源码和依赖锁定位于 `tailscale/`；本次使用 Go 1.27.3、JDK 17、Android SDK 35 和 NDK r28c 重建：

```powershell
.\scripts\Build-TailscaleSdk.ps1 -NdkDirectory '路径\android-ndk-r28c' -GoExecutable '路径\go.exe'
```

该脚本使用官方 gobind 生成 JNI，通过 Go/NDK 编译原生库并打包 AAR，附带依赖许可证。Android 网络接口由 Java API 提供给 Tailscale netmon，避免应用权限下 Go netlink 枚举失败。

## 服务器地址建议

- V4.7 起仅允许 HTTPS；ZeroTier 使用项目私有 CA 签发的 IP 证书
- 模拟器连接主机：`https://10.0.2.2:8000`，证书必须包含 `10.0.2.2` IP SAN
- 局域网/外网壳访问：优先填 Tailscale HTTPS 地址
- 如果前面启用了 Caddy 基础登录，还需要在设置页填用户名和密码

## 说明

测试覆盖手机版更新选择、版本比较、二进制 CONNECT 通道往返与模拟器上的原生节点初始化。真实手机首次授权后的蜂窝网络监控、音频和录像仍需在该手机验证。
