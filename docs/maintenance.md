# Amadeus Link 维护指南

以下命令从仓库根目录执行。

## 组件

两版使用 [VERSION](../VERSION) 中的版本，个人版另有内部构建编号。旧版 amadeus-home 的采集器目录是迁移前快照，WhatsApp 身份、工具和 IBM 控制仍由 Lab 管理。

| 范围 | 个人版 | 群友版 |
|---|---|---|
| Rust 共用核心 | 硬件采样、前台游戏识别、PresentMon、帧时间、FPS、1% Low、P99 | 相同 |
| 采集范围 | 固定目录、自定义规则和全屏候选，支持切出后显示上次读数 | 固定目录和 Steam 游戏索引，切出后仅保留 Steam 可确认的运行状态 |
| 运行 | Go 管理 Windows 服务、登录助手、桌面管道、ADLX 和局域网出口，Rust DLL 提供识别和帧采集 | Rust 用户进程经 HTTPS 主动上报，支持绑定本人正常关机、Steam 游戏控制及雷神操作 |
| 温度 | 可选 C# 服务 | C# 子进程和可选的只读 CPU 服务 |
| 图表 | 现有 IBM 数据源 | 同一个 VictoriaMetrics 实例，独立 group_pc 标签，管理员面板 |

## 使用和发布

参见[群友版](../collector/README.md)、[安装包](../collector/installer/README.md)、[接收端](../collector/server/README.md)。个人版用 `python3 scripts/package-ibm5100.py --help` 查看参数。私有打包产物带本机监控端配置，仅用于本人设备。不要上传个人版或把部署密钥写入仓库。

群友版按下方范围验证，通过后直接沿用原渠道发布，无需逐版请示。只改接收端、开发工具或说明时不发客户端。先验证功能并保留上个版本，再按版本规则构建一次正式包，核对包内文件。同一个包用于必要的 Windows 测试、签名和发布。

正式提交推到 main 后执行一次 `python3 scripts/publish-group.py <安装包> --channel-file <仓库外的渠道文件> --signing-key <仓库外的签名私钥> --apply`。发布器先检查安装包并用客户端验签，只上传一次安装包。主地址回下载通过后，网关核对摘要并复制到兼容地址。两个地址都验证通过后才更新签名文件，再回下载核对。只做本地预览时省略 `--apply`。成功后创建并核对远端标签和 GitHub Release，无需再次下载。中断时先核对已完成的步骤，避免重复上传或误发其他文件。

渠道文件保存首次随机生成的 32 位十六进制值，此后复用。发布脚本只接受含生产接收域名的群友安装包。网关复用 Caddy 的 HTTPS 443，目录为 /var/lib/caddy/file-share/collector-渠道值。链接长期有效，持有者可下载。0.1.5 及更早的群友版需要手动覆盖安装一次。0.1.6 起自动检查签名更新。

## 版本管理

产品版本只读取根目录 VERSION。Cargo 包为内部组件，保留 0.0.0 且禁止发布到 crates.io。候选构建用提交 SHA 区分，正式发布前在已验证的 main 上执行 `bash scripts/amadeus-version.sh bump patch`。补丁位满十进一，例如 0.1.9 到 0.2.0。次版本和主版本分别用 minor 和 major。

RELEASE_NOTES.md 首行写隐藏版本标记 `<!-- Amadeus Link X.Y.Z -->`。GitHub Release 标题用 `Amadeus Link X.Y.Z`，正文使用 `bash scripts/amadeus-version.sh notes` 的输出，不重复标题。只写本次中文说明，按新功能、修复、其它变更排列。用 `bash scripts/amadeus-version.sh check` 验证。正式提交只包含 VERSION 和 RELEASE_NOTES.md，标题为 `chore(collector): release vX.Y.Z`，单父提交。验证后同步 main，发布并回下载验签，核对同一 SHA 的 `vX.Y.Z` 标签和 GitHub Release。保留原下载渠道和上一版可回滚副本。产品仓库独立发布，不触发 Lab 部署。

## 验证

用上次正式标签到本次提交的差异选检查，包含尚未发布的改动。先用脱敏故障样例复现，再验证成功、失败和不得执行的情形。相同输入已通过的项目直接复用。只改版本和说明时检查版本格式与包内版本，不重复功能测试。

| 变更 | 验证 |
| --- | --- |
| 雷神 | `pwsh -NoProfile -File collector/src/booster/test.ps1`，在 collector 下执行 `cargo test --locked --bin amadeus-collector`。回放本次故障，区分暂停计时、停止加速、客户端退出和未确认。涉及 Windows 专用代码时补对应平台检查。 |
| Steam、游戏控制 | 测受影响的请求、回执与超时，组合验证步骤顺序、失败停止、重复请求。 |
| 接收端、个人版、仪表板 | 分别跑下方对应组件的测试。修改共用契约时覆盖双方和旧版本兼容。 |
| 安装、升级、设备身份、自启、权限或打包链路 | 用同一个正式包在隔离 Windows 账户实测相关路径，覆盖静默升级、保留身份、禁止降级、卸载和重装。 |
| 发布工具 | 测版本、验签、发布顺序与故障中止，使用本地夹具。 |

纯业务逻辑修复无需等待个人电脑开机跑整套安装测试。需要实机才能验证的具体风险单列，不能将模拟结果当成实测。影响范围不明、跨组件大改或用户指定时执行全量检查。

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
