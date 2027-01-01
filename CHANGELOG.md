# Changelog

## Unreleased

- 通过适配器鉴权 client 解析 `coverArt` 封面，歌曲、专辑、艺人与歌单封面交由宿主统一缓存。
- 适配媒体库提供者：声明 `mediaLibrary`，提供全部歌曲分页和带元数据的喜欢曲目分页，连接后从 Nons 媒体库访问。
- 修复歌单、专辑与艺人曲目列表被二次转换导致的 `invalidData`（"音乐来源返回了无效数据"）错误。
