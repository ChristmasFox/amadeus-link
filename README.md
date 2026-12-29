# Amadeus Collector

Windows x64 个人版和群友版的维护仓库。两版使用 [Cargo.toml](collector/Cargo.toml) 中的版本，个人版另有内部构建编号。旧版 amadeus-home 的采集器目录是迁移前快照，WhatsApp 身份、工具和 IBM 控制仍由 Lab 管理。

| 范围 | 个人版 | 群友版 |
|---|---|---|
| Rust 共用核心 | 硬件采样、前台游戏识别、PresentMon、帧时间、FPS、1% Low、P99 | 相同 |
| 采集范围 | 固定目录、自定义规则和全屏候选，支持切出后显示上次读数 | 固定目录和 Steam 游戏索引，切出后仅保留 Steam 可确认的运行状态 |
| 运行 | Go 管理 Windows 服务、登录助手、桌面管道、ADLX 和局域网出口，Rust DLL 提供识别和帧采集 | Rust 用户进程经 HTTPS 主动上报，无远控 |
| 温度 | 可选 C# 服务 | 可选 C# 子进程 |
| 图表 | 现有 IBM 数据源 | 同一个 VictoriaMetrics 实例，独立 group_pc 标签，管理员面板 |

## 使用和发布

参见[群友版](collector/README.md)、[安装包](collector/installer/README.md)、[接收端](collector/server/README.md)。个人版用 `python3 scripts/package-ibm5100.py --help` 查看参数。私有打包产物带本机监控端配置，仅用于本人设备。不要上传个人版或把部署密钥写入仓库。

群友版构建后先做 Windows 静默升级、保留身份及卸载测试。使用 `python3 scripts/publish-group.py <安装包> --channel-file <仓库外的渠道文件> --signing-key <仓库外的签名私钥>` 检查，追加 `--apply` 发布。渠道文件保存首次随机生成的 32 位十六进制值，此后复用。发布脚本只接受含生产接收域名的群友安装包，先替换安装包，再发布对应签名，两份文件均重新下载校验。网关复用 Caddy 的 HTTPS 443，目录为 /var/lib/caddy/file-share/collector-渠道值。链接长期有效，持有者可下载。0.1.5 及更早的群友版需要手动覆盖安装一次。0.1.6 起自动检查签名更新。

## 验证

```sh
(cd collector && cargo fmt --check && cargo test --locked && cargo clippy --locked --all-targets -- -D warnings)
(cd collector && cargo clippy --locked --target x86_64-pc-windows-gnu --features personal --all-targets -- -D warnings)
(cd collector/server && python3 -B -m unittest)
(cd ibm5100 && go test -race ./... && GOOS=windows GOARCH=amd64 go vet ./...)
python3 -B -m unittest discover -s tests
python3 grafana/dashboard.py > /tmp/group-pcs.json
```

Grafana 由原有的 IBM-5100 文件提供程序加载 group-pcs.json。部署前确认组织仅有管理员，禁用匿名访问，核对既有数据源和 90 天保留策略。设备选择器显示所选时段内有历史样本的随机代号。切勿开放此数据源给群友，设备筛选器不提供鉴权。重新绑定会换代号。客户端只读查询仍按发言人隔离。

Grafana 面板生成时可传入 --labels <仓库外的 JSON 文件>，按设备代号指定显示名称，未命名设备仍由数据源发现。
