# Windows x64 用户安装包

在 Apple Silicon 的 collector 目录构建。需要 Python 3.11、curl、Rust 工具链及其 Windows GNU 目标、MinGW-w64、NSIS 3 和 7z。脚本从根目录 VERSION 读取产品版本，校验 PresentMon 2.6.1、传感器依赖和两个无控制台程序的格式。构建完成后自动解压，逐文件核对安装包中的内容。

```sh
brew install mingw-w64 makensis p7zip
rustup target add x86_64-pc-windows-gnu
AMADEUS_COLLECTOR_HOST=collector.example.invalid python3 installer/build.py --output "/tmp/Amadeus Link.exe"
```

省略 `--output` 时默认输出到 `~/Downloads/Amadeus Link.exe`。正式发布时保留旧客户端使用的兼容地址，两个文件回下载校验后才更新签名。

示例地址以 .invalid 结尾，生成仅供本地检测的安装包，禁用联网绑定和登录自启，正式打包时将其换成实际的 HTTPS 接收域名。构建脚本只接受不带端口、路径和协议的域名。输出文件必须位于仓库外且尚不存在。构建不签名，不发布安装包。

## 正式包准备

在已配置 STEAM_API_KEY_FILE 的环境用 node 运行 scripts/steam-games.cjs，标准输出保存到仓库外的 games.json。使用 python3 scripts/steam-index.py <games.json> <新建输出目录> 生成同批 steam.bin 和 steam.sqlite。发布前将数据库原子替换到接收端数据目录和历史读取端的 steam 目录，保留旧副本。前台游戏索引随版本重新生成，无需维护逐个游戏的规则。

构建时 AMADEUS_STEAM_INDEX 指向 steam.bin，AMADEUS_UPDATE_CHANNEL 取自固定渠道文件。正式发布入口见仓库 README。签名文件由 64 字节 Ed25519 签名和被签消息组成。消息绑定群友版、目标平台、三段版本号、文件长度和 SHA-256。私钥仅在发布主机上保存，禁止放入构建载荷或仓库。首次发布或换钥前须核对内置公钥。

## 安装和维护

- 程序安装到当前用户的 `%LOCALAPPDATA%\Programs\AmadeusCollector`，设备身份单独保存在 `%LOCALAPPDATA%\AmadeusCollector\state`。
- 双击安装包后，已绑定设备恢复采集，新设备进入绑定流程。开始菜单中的 Amadeus Link 可打开管理界面。加 `/S` 可静默安装或升级。
- 重复安装同版会修复程序。高版本覆盖升级，低版本拒绝安装。升级前先关闭管理窗口，安装程序会通知后台实例退出。
- 检测到旧版 IBM 服务或桌面登录项时，保留旧版并禁止新版自动启动。要单独对照硬件读数，可通过非交互 SSH 执行对照脚本。
- 从 Windows 已安装的应用中卸载。默认保留设备身份。选择解绑时如果服务器不可达，卸载会中止。静默卸载始终保留设备身份。

## 实机验收

按[验证范围](../../docs/maintenance.md#验证)决定是否实测安装。改动安装、更新、自启、身份、权限或打包链路时，在隔离测试账户用同一正式包检查首装、同版修复、升级、禁止降级、登录启动、保留绑定重装和主动解绑。每次都应只有一个后台实例，不出现控制台。涉及旧服务共存时另验没有新登录项、原服务持续运行。构建时的解包校验不能代替这些运行时检查。

0.1.9 的群友版管理窗口显示最近一次成功上报的帧率、温度及更新状态。点击「检查更新」可立即检查，确认后安装，自动检查仍在后台运行。目标版本实际启动后才显示已更新。若 3 分钟内仍在使用原版本，显示未确认安装成功。单次启动失败或校验失败不会卸载当前程序。Windows 交叉编译需要 windres，MSVC 构建需要资源编译器 rc.exe。

## 配置温度和帧率权限

双击正式安装包，或从开始菜单打开采集器，点「配置权限」。选择跳过或取消 UAC 时仍能使用普通采集。后台静默升级与登录启动跳过权限向导。首次加入性能日志用户组后请注销再登录，帧率需实际进入游戏后核实。

权限向导校验桌面账号，只为该账号配置本地性能日志组。确认后在受保护的 Program Files 目录安装独立 CPU 读取组件。缺少 PawnIO 时单独确认驱动安装，未安装驱动则跳过服务注册。已注册的服务随系统自动启动，只通过本机只读共享内存提供 CPU 温度和功耗。卸载时按安装记录清理服务和本次新增的组成员资格，保留原有权限及独立安装的驱动。取消清理则取消卸载。

正式构建另需 Go 工具链，设置 AMADEUS_IBM_TOOLS 指向包含 PawnIO_setup.exe 和 PawnIO-COPYING.txt 的已核验目录。构建使用个人版固定摘要，驱动安装前还需通过 Windows 签名校验。
