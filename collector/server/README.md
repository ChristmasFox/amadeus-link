# M204 采集接收服务

仅依赖 Python 3.11+ 标准库。在本目录运行 `python3 -B -m unittest -v`，测试使用临时数据库、随机凭据和两个回环端口。生产进程运行 `python3 -I -B collector.py`。数据库目录由服务用户独占并持久化，容器重建时保留。不要将数据库、密钥或请求体提交入库。

| 配置 | 默认值与用途 |
|---|---|
| `AMADEUS_COLLECTOR_TOKEN` | 未设置时读取 `/run/secrets/amadeus_collector_token`。与 Lab 共享的独立随机密钥，32–256 个非空白可打印 ASCII 字符。 |
| `AMADEUS_COLLECTOR_DB` | 当前目录的 `collector.sqlite3`，生产环境指向可写持久卷。 |
| `COLLECTOR_CATALOG` | 仓库中的 `ibm5100/games.json`。容器内需指定只读挂载路径，数字编号 0 表示未知。 |
| `COLLECTOR_PUBLIC_HOST`、`COLLECTOR_PUBLIC_PORT` | 本机回环、19283，仅接受设备接口。经受保护的中继接入 HTTPS 网关。 |
| `COLLECTOR_PRIVATE_HOST`、`COLLECTOR_PRIVATE_PORT` | 本机回环、19284，仅供 Lab 私网调用。禁止映射至公网或转发到 VPS。 |

所有请求使用 POST、`Content-Type: application/json`、`Authorization: Bearer …`。单次请求体最多 4096 字节。HTTPS 网关只放行下列设备路由，禁记 Authorization 和请求体，限制请求大小、并发、速率和超时。两端口独立限流，各自每分钟最多 600 次、同时最多 12 个请求，每个设备每分钟最多 90 次，每个申请人每分钟最多 8 次认领。超过限制可能返回 429 或关闭连接。每个设备每秒最多保留一次上报。

## 绑定与查询

设备密钥由 Windows 随机生成并保留，传输格式为 64 位小写十六进制。服务端保存设备密钥和用户标识的 SHA-256 摘要。群里只用短码，持有短码只能申请绑定。确认时应核对 Kurisu 回复的申请人和六位数字。

1. `/v1/pair` 提交 `{}`，返回 pending 和十分钟有效的 `code`。重复调用保持当前状态，不延长有效期。`/v1/status` 提交 `{}` 查询状态。
2. Lab 从可信发送者信息确定 `personId`，用内部密钥调用 `/internal/claim`，传入 `personId` 和 `code`。返回 claimed 和六位字符串 `challenge`。同一人同一码可重试。每人和每台设备只能拥有一个待确认或已确认关系。
3. 电脑调用 `/v1/confirm`，传入当前 `challenge` 和布尔值 `accept`。同意后进入 bound，短码失效。拒绝后返回新的 pending 短码。逾期后重新申请。
4. `/v1/push` 接收 bound 设备的 `metrics` 数字字典和可选布尔值 `history`。允许的字段和单位见 `collector.py` 中的 `LIMITS`。不接受进程名、路径、地址、游戏截图或额外字段。实时查询仅保存最近一次样本，超过十分钟查询不返回，后台每分钟清理过期行和样本。
5. Lab 调用 `/internal/query` 只传当前 `personId`。结果包括 `state`，有数据时包含 `metrics` 和接收后经过的整数秒 `ageSeconds`。没有数据不能判定电脑关机。
6. Lab 调用 `/internal/revoke` 传当前 `personId`，或设备调用 `/v1/reset` 提交 `{}`，均移除绑定、设备代号映射和最新读数。已入队或落库的历史按原保留策略清理。重新绑定需要新的申请及本机确认。

成功返回 HTTP 200。参数错误返回 400，认证失败 401，未知路径或短码不可用 404，绑定冲突 409，正文过大 413，限流 429，存储暂时不可用 503。设备接口不接受外部提交的关机操作。

## 本人电脑控制

新版通过私有监听器的 `POST /internal/control` 处理已确认绑定的本人请求。必须持有内部令牌。Lab 负责从可信发送者信息确定 personId，并只提交本人明确要求的动作。设备端没有选择收件人或提交动作的接口。

* 请求仅含 personId、op（submit 或 receipt）、id（每条消息每个步骤稳定的 64 位小写十六进制编号）、action、appId。library 在 0.5.3 起可按 AppID 查询，0 返回清单。shutdown 和 steam_status 的 appId 固定为 0。launch、close、update、boost_start 的 appId 为 1 至 9999999 的整数。boost_open、boost_pause、boost_exit、boost_status 还可使用 0。
* steam_status 只检查 Steam 就绪情况。boost_exit 只退出已暂停的雷神。两者要求客户端至少为 0.5.0，入队和交付时分别校验。版本过低或缺失时返回服务保留状态 upgrade_required，不向旧客户端交付。
* 已绑定的设备启用控制时，随 /v1/push 发送随机的 64 位小写十六进制 controlNonce。按最近一次上报的控制开关接单，不要求刚上报过心跳。新任务限 15 秒内交付，响应中的 control 包含 id、action、appId、nonce、expires（Unix 秒）。同一事务只交付一次。0.5.3 起独立轮询，采样请求标记 telemetryOnly，关闭控制后发送空值，下次上报会撤销排队任务。撤销绑定即删除任务和回执，已交付的操作无法撤回。
* 设备向 /v1/status 仅提交 controlId、result、detail。result 是 1 至 40 位小写英文、数字、下划线组成的代码，以英文字母开头。detail 为可打印文本，可含换行 LF，最多 3000 个 UTF-8 字节，允许空串。完整请求体上限 4096 字节。不上传路径、账号、窗口标题、凭据或原始日志。received 表示客户端接单，最终回执可按原编号补传，截止时间为提交后 60 秒。Lab 应将 detail 当作不可信的设备数据。
* 返回 status，必要时附 detail。queued、delivered、busy、unbound、unavailable、unknown、expired、rejected 为服务保留状态，其余为设备回执。无回执不表示操作失败，禁止自动重试。任务按设备串行，只有等待交付或等待回执的任务占用设备，收到结果后可立即接受新请求。任务与详情在 expires 后 5 分钟起定期清除，单独保留无身份的请求编号 24 小时防止重复交付。

## 兼容旧版正常关机

旧版内部接口 /internal/shutdown 供 Lab 请求关机。内部令牌与专用签名同时校验。数据库同目录私有文件 shutdown.json 权限 0600，必须同时固定已绑定的 person、device 摘要、目标网卡六字节的 SHA-256 摘要 adapter 及专用随机 key。缺失或不匹配时不可用，设备解绑时待处理项随之删除。

设备开启功能时在 /v1/push 附加一次性 shutdownNonce。接收端在入队后 15 秒内仅向匹配的已绑定客户端交付一次。客户端核验本次随机数和网卡后调用本机系统目录中的正常关机程序，参数固定，禁止强制关闭。通过 /v1/status 返回结果。回执丢失不能证明关机，禁止自动重发。

## 接入 Lab

在 OrbStack 的 Lab 主机使用 compose.yaml。准备只允许服务账户访问的持久目录 COLLECTOR_DATA_DIR，并将 COLLECTOR_UID、COLLECTOR_GID 设为可读共享密钥的账户。COLLECTOR_TOKEN_FILE 指向独立随机密钥文件，建议 64 位小写十六进制、权限 0600。同一个文件以只读方式挂载到 OpenClaw 的 /run/secrets/amadeus_collector_token。未配置密钥时插件不提供工具。密钥、数据库和隧道配置都留在仓库外。

用 `docker compose config --quiet` 检查配置。服务由 Compose 管理，CPU 上限半核，内存上限 64 MiB。设备端口 19283 仅发布到 Lab 主机回环，19284 仅在 amadeus_network 内通过 collector 服务名访问。升级前保存旧文件和 SQLite 一致性备份。回滚时停止新容器，恢复旧文件和必要的数据库备份，再用原配置启动。

VPS 上的 Caddy 复用 HTTPS 443。将两个 frpc 片段分别合入 Lab 和 VPS 的已认证客户端配置，使用相同的高强度 COLLECTOR_TUNNEL_KEY，独立于 API 密钥。两端应属于相同 FRP 用户。Lab 客户端需要能访问本机回环端口，VPS 侧的 frpc 访问端只绑定回环 19283。若 VPS 只有 frps，需要单独运行受 systemd 管理的 frpc 访问端，增加一个轻量进程。不把内部端口加进公网允许列表。

分别执行 `frpc verify -c 文件名`，设置 COLLECTOR_HOST 为安装包对应的独立域名，再用 `caddy validate --adapter caddyfile --config Caddyfile.example` 检查。上线前核实 DNS、证书和密钥挂载，检查 /internal/query 在公网返回 404，再通过本人确认验证绑定、上报、查询和撤销。撤回时先移除 Caddy 路由和隧道，再停接收容器，保留数据库和密钥。

## 群友历史

每份上报仅在 history 为 true 时进入历史队列。0.1.4 不传这个字段，维持原行为。各次绑定使用独立随机代号。数据目录下的 history 子目录需要与接收服务同属一个 UID，权限 0700。预先创建该目录再启动 Compose。队列与最新读数一起事务写入，最多保留 5 万条待传样本。故障重试可能重复写入相同时间戳，超过容量时移除最老的待传样本。

Compose 的 history 容器只挂载队列和代码，使用 ano_internal 访问 VictoriaMetrics 的导入接口，限制为 0.25 核、48 MiB，不发布端口。持久化使用已有的 VictoriaMetrics 数据卷和 90 天保留策略。用 docker compose ps 和队列表 samples 的条数检查积压。回滚时先停止 history，再恢复备份的 compose.yaml 和接收器并重建，保留数据目录。

`POST /internal/device` 按 Lab 验证的 personId 返回绑定状态、指标目录和当前绑定的历史代号。仅内部使用。待确认设备按未绑定处理，禁止把代号或验证信息转给聊天模型。

0.1.7 起 /v1/push 可附带 collectorVersion（三段数字）。接收端以设备为单位保留最后报告的版本和时间，内部 query、device 返回 collectorVersion 与 versionAgeSeconds。版本信息独立于性能样本有效期，解绑或无版本客户端再次上报时清除，不进入历史队列。版本由客户端自报。
