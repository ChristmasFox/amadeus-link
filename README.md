<p align="center">
  <img src="collector/link/ui/mark.svg" width="80" height="80" alt="Amadeus Link 图标">
</p>
<h1 align="center">Amadeus Link</h1>
<p align="center">在 Windows 上查看电脑连接质量、硬件读数和游戏状态，管理自己的远程控制权限。</p>
<p align="center">
  <a href="https://github.com/ChristmasFox/amadeus-link/releases">版本记录</a> ·
  <a href="collector/installer/README.md">本地构建</a> ·
  <a href="collector/server/README.md">自托管</a> ·
  <a href="docs/maintenance.md">开发与发布</a>
</p>

## 界面预览

概览优先显示最近一次成功上报、请求往返耗时和最近 20 次以内的成功率。遇到断连时，可以结合上报间隔和连续失败次数判断数据是否仍在更新。延迟取自实际 HTTPS 请求，不额外测速，也不代表游戏延迟。

| 概览 | 游戏服务 |
|:---:|:---:|
| [![概览](docs/screenshots/home.png)](docs/screenshots/home.png) | [![游戏服务](docs/screenshots/games.png)](docs/screenshots/games.png) |

| 隐私与权限 | 设置 |
|:---:|:---:|
| [![隐私与权限](docs/screenshots/privacy.png)](docs/screenshots/privacy.png) | [![设置](docs/screenshots/settings.png)](docs/screenshots/settings.png) |

截图来自管理窗口的网页预览，使用示例数据。点击图片可查看原图。

## 开始使用

- **本机检测**　按[构建指南](collector/installer/README.md)生成 Windows x64 安装包。示例配置禁用联网绑定和登录自启，适合先检查 CPU、GPU、内存和帧率读数。
- **已绑定的电脑**　从 Windows 开始菜单打开 Amadeus Link。进入「游戏服务」查看 Steam 游戏及更新状态，进入「设置」检查帧率和温度采集权限。关闭窗口后，Rust 后台继续运行。只有打开管理窗口时才加载 Tauri 和 WebView2。
- **自托管**　先部署[接收服务](collector/server/README.md)，再使用自己的 HTTPS 域名构建客户端。远程控制还需要身份验证和消息入口。GitHub Releases 提供源码和变更记录，已安装的正式版沿用签名更新渠道。

## 隐私与控制

「本人远程控制」统一管理正常关机、Steam 游戏控制和雷神加速器操作。控制请求须匹配绑定身份。远程开机还需要为目标网络单独配置唤醒通道。

首次绑定默认保留约 90 天历史记录，可在「概览」或「隐私与权限」中关闭。升级会保留已有选择。详见[上报统计与窗口权限](collector/link/README.md)。

## 许可

本项目的原创代码采用 [MIT 许可](LICENSE)，沿用 Amadeus Home 的许可和版权声明。第三方组件及资源遵循各自的许可，见 [窗口组件声明](collector/link/notices/)、[传感器声明](collector/sensors/NOTICE.txt) 和安装包内的许可证。
