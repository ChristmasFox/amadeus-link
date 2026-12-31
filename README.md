# Amadeus Link

Amadeus Link 是 Windows x64 电脑助手，提供硬件性能采集、游戏帧率监测、上报诊断和本人设备控制。后台由 Rust 实现，按需打开的管理窗口使用 Tauri 和 WebView2。

## 快速开始

- [构建本地检测版](collector/installer/README.md)可在不接入远程服务的情况下查看本机读数。
- [管理窗口](collector/link/README.md)说明上报延迟、成功率和采集状态。
- [接收服务](collector/server/README.md)说明设备绑定和自托管接口。远程控制还需要独立部署身份验证和消息入口。仓库不提供生产凭据、签名私钥或现成的云服务授权。

## 组件

两版使用 [VERSION](VERSION) 中的版本，个人版另有内部构建编号。旧版 amadeus-home 的采集器目录是迁移前快照，WhatsApp 身份、工具和 IBM 控制仍由 Lab 管理。

| 范围 | 个人版 | 群友版 |
|---|---|---|
| Rust 共用核心 | 硬件采样、前台游戏识别、PresentMon、帧时间、FPS、1% Low、P99 | 相同 |
| 采集范围 | 固定目录、自定义规则和全屏候选，支持切出后显示上次读数 | 固定目录和 Steam 游戏索引，切出后仅保留 Steam 可确认的运行状态 |
| 运行 | Go 管理 Windows 服务、登录助手、桌面管道、ADLX 和局域网出口，Rust DLL 提供识别和帧采集 | Rust 用户进程经 HTTPS 主动上报，支持绑定本人正常关机、Steam 游戏控制及雷神操作 |
| 温度 | 可选 C# 服务 | C# 子进程和可选的只读 CPU 服务 |
| 图表 | 现有 IBM 数据源 | 同一个 VictoriaMetrics 实例，独立 group_pc 标签，管理员面板 |

## 使用和发布

参见[群友版](collector/README.md)、[安装包](collector/installer/README.md)、[接收端](collector/server/README.md)。个人版用 `python3 scripts/package-ibm5100.py --help` 查看参数。私有打包产物带本机监控端配置，仅用于本人设备。不要上传个人版或把部署密钥写入仓库。

群友版构建后先做 Windows 静默升级、保留身份及卸载测试。使用 `python3 scripts/publish-group.py <安装包> --channel-file <仓库外的渠道文件> --signing-key <仓库外的签名私钥>` 检查，追加 `--apply` 发布。渠道文件保存首次随机生成的 32 位十六进制值，此后复用。发布脚本只接受含生产接收域名的群友安装包，先替换安装包，再发布对应签名，两份文件均重新下载校验。网关复用 Caddy 的 HTTPS 443，目录为 /var/lib/caddy/file-share/collector-渠道值。链接长期有效，持有者可下载。0.1.5 及更早的群友版需要手动覆盖安装一次。0.1.6 起自动检查签名更新。

## 版本管理

产品版本只读取根目录 VERSION。Cargo 包为内部组件，保留 0.0.0 且禁止发布到 crates.io。候选构建用提交 SHA 区分，正式发布前在已验证的 main 上执行 `bash scripts/amadeus-version.sh bump patch`。补丁位满十进一，例如 0.1.9 到 0.2.0。次版本和主版本分别用 minor 和 major。

RELEASE_NOTES.md 只写本次中文说明，按新功能、修复、其它变更排列。用 `bash scripts/amadeus-version.sh check` 验证。正式提交只包含 VERSION 和 RELEASE_NOTES.md，标题为 `chore(collector): release vX.Y.Z`，单父提交。验证后同步 main，发布并回下载验签，核对同一 SHA 的 `collector/vX.Y.Z` 标签和 GitHub Release。保留原下载渠道和上一版可回滚副本。产品仓库独立发布，不触发 Lab 部署。

## 验证

```sh
(cd collector && cargo fmt --check && cargo test --locked && cargo clippy --locked --all-targets -- -D warnings)
(cd collector && cargo clippy --locked --target x86_64-pc-windows-gnu --features personal --all-targets -- -D warnings)
(cd collector/server && python3 -B -m unittest)
(cd ibm5100 && go test -race ./... && GOOS=windows GOARCH=amd64 go vet ./...)
python3 -B -m unittest discover -s tests
python3 grafana/dashboard.py > /tmp/labmen-collector-health.json
```

Grafana 使用两个独立的仪表板。登录版 labmen-collector-health.json 支持设备选择、版本、诊断、游戏统计和主进程资源读数。用 --labels 指定仓库外的设备代号与显示名映射，其他设备由数据源发现。

公开对比页 group-pcs.json 必须额外指定 --public-owner 和单独审核的 --labels 映射，只包含个人电脑与明确选定的设备。公开页固定查询范围并聚合去除设备标签，不依赖模板变量。设备重新绑定后须重新核对映射。生成的配置包含内部选择器，不提交仓库。匿名访问仅通过 Grafana 已分享的仪表板，禁止开放数据源。发布前备份，发布后检查匿名返回的元数据及所有面板响应。


## 许可

本项目的原创代码采用 [MIT 许可](LICENSE)，沿用 Amadeus Home 的许可和版权声明。第三方组件及资源遵循各自的许可，见 [窗口组件声明](collector/link/notices/)、[传感器声明](collector/sensors/NOTICE.txt) 和安装包内的许可证。

仓库原名为 `amadeus-collector`。旧版安装目录、签名更新协议和 `collector/vX.Y.Z` 标签前缀保持兼容。
