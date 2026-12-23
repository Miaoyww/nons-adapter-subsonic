# Nons Subsonic 适配器

使用 Rust 和 Nons 通用 WASM Component Host 接入 Subsonic 兼容音乐服务器。

## 支持范围

- 账号密码连接，兼容 Subsonic、Navidrome、OpenSubsonic、Airsonic、Gonic 等使用标准 Subsonic API 的服务。
- 原始文件播放；可在适配器设置中选择 96–320 kbps 的服务器 MP3 转码。
- 作为媒体库提供者提供歌曲、专辑、歌手和歌单浏览，以及专辑、歌手和歌单歌曲读取。
- 喜欢状态读取与 `star`／`unstar` 写入。
- 支持通过适配器 client 读取 Navidrome／Subsonic 封面；宿主只获取不透明引用和内部解析结果，认证参数不暴露给 WebView。
- 听歌记录页当前为空；服务器歌单只读。

连接成功后会作为媒体库提供者出现在 Nons 的“媒体库”页面，不切换到流媒体当前来源。凭据以不透明数据交给 Nons 账号管理器，适配器不写入配置或日志。服务器地址和账号属于连接凭据；同一时间使用当前账号访问该来源。

## 开发

```powershell
cargo test --manifest-path Cargo.toml --locked
node scripts/build.mjs
```

构建产物位于 `dist/`：

- `manifest.json`
- `adapter.component.wasm`

将这两个文件放在 ZIP 根目录即可由 Nons 的适配器安装页导入和授权。

## 权限

- 系统能力：生成 Subsonic 请求盐值和随机凭据标识。
- 账号凭据：读取当前连接并将连接结果交给账号管理器。

HTTP 由 Nons 通用 Host 提供，不申请网络目标白名单；实际连接只访问用户填写的服务器。
