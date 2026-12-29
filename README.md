<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="android/assets/ui/brand_icon_dark.png">
    <img src="android/assets/ui/brand_icon_dark.png" alt="NCLR" width="160">
  </picture>
</p>

<p align="center">
  <b>NCLR (Native Craft Launcher) for Android — Horizon 引擎的安卓移植版。</b><br>
  Minecraft 26.3, rewritten from scratch in Rust, now running on Android.
</p>

<p align="center">
  <b>Android 移植作者：</b><a href="https://github.com/wujiu666yufvggggh"><b>d1sm4l</b></a>（<code>@wujiu666yufvggggh</code>）
</p>

<h2 align="center">NCLR Android</h2>

NCLR 是基于 [Horizon](https://github.com/horizon-rust/horizon) 的 Android 启动器移植项目，保留 Horizon 自有 Rust 引擎与模组系统（`.hmod`），并提供从传统 Java 启动器迁移的完整工具链。

- **原生启动器：** 独立 Android 界面（首页、实例、资源、模组、账号、设置），启动游戏后才进入引擎，冷启动更快。
- **图形后端：** 单个 APK 内置 **OpenGL / Vulkan / 自动**，在「设置 → 渲染接口」切换，下次启动游戏生效。
- **模组系统：** 支持 Horizon 原生 `.hmod`，Android 端内置 wasm 运行时（Pulley 解释器，不申请可执行内存），可直接加载 wasm 行为模组；WASM 标准库与 iOS 端一致，包含当前成员与 3 个历史 numeric SDK 兼容成员。
- **本地模组管理：** 启动器内列出 `horizon-mods/*.hmod`，可一键启用 / 停用。
- **Java 模组一键迁移：** 在「资源 → 模组」导入 `.jar`，或把 `.jar` 丢进 `Android/data/top.nclauncher.android/files/horizon-mods-inbox/`，启动器后台自动识别 **Fabric / Quilt / Forge / NeoForge** 模组，把方块、物品、配方、战利品表、标签、模型与材质转换为符合 NCLR 规格、可加载的 `.hmod`。
- **一键导出 Rust 工程：** 迁移时同步生成 `cargo-horizon-mod` 兼容的 Rust 工程模板（`Cargo.toml`、`src/lib.rs`、`PORT.md`、`conversion-report.json` 与已转换的 `assets/`、`data/`），方便把 Java 行为逻辑继续用 Rust 重写。
- **设置页与 iOS 对齐：** 资源下载并发、共享游戏设置、更多版本联机、WASM 模组内存 / 执行栈 / 单次调用时限、界面动效、启动器开场动画、外接鼠标与陀螺仪偏好、清除本地启动器数据。WASM 相关参数写入引擎已有的 `horizon-mods.txt` / `horizon-android.env`，不修改引擎源码。
- **模组分组：** 模组页本地列表按「原生 HMOD」与「Java 迁移」分组，并保留每个模组的启用 / 停用开关与转换报告。
- **首页站姿皮肤：** 首页站立角色按当前账号皮肤（Microsoft / 离线账号）实时绘制 Minecraft 六面 3D 模型，脚底与草地岛屿接触并做前景草遮挡，支持拖动旋转、松手自动回正，不再是平面贴图叠加。
- **官方新版触控板：** 「触控」页内置与官方 iOS 一致的 15 键默认布局（移动、疾跑、跳跃、潜行、攻击、使用、暂停、聊天、隐藏界面、调试、视角、背包、副手、键盘、盾牌），写入引擎已支持的 `touchpad.json` / `keymap.json`，不改引擎源码即可生效；支持拖动按钮改位置、调节大小与透明度、增删自定义按键并绑定键盘按键，也可以一键恢复官方默认。
- **启动封面与点击反馈：** 启动游戏前显示 NCLR 品牌图标、标题与进度条封面，避免与旧版 Rust 启动器混淆；所有按钮与卡片带按压缩放和透明度反馈。

<h2 align="center">构建</h2>

推送到 `main` 后，GitHub Actions（`.github/workflows/android.yml`）会自动构建并上传单个 APK：

- `NCLR-android-0.5`（OpenGL / Vulkan 在启动器设置内切换）

本地构建需要 Android SDK / NDK、JDK 以及 Rust Android 工具链，主要源码位于：

- `android/src/top/nclauncher/android/`：Android 启动器与迁移工具（`LauncherActivity.java`、`JavaModConverter.java`、`SkinModelView.java`、`TouchLayoutEditor.java`）
- `crates/horizon-android/`：Horizon 的 Android 引擎接入
- `crates/horizon-mod-wasm/`：Android wasm 模组运行时
- `android/res/`、`android/assets/`：启动器资源与图标

更多引擎文档见 [docs](docs/README.md)。

<h2 align="center">致谢</h2>

NCLR Android 由 **d1sm4l** 移植与维护。底层的 Horizon 引擎、模组 API 与桌面端生态由 **Horizon Team** 打造（创始人 [Ludovic Marie](https://lu4ovic.com)，以及 [所有贡献者](https://github.com/horizon-rust/horizon/graphs/contributors)）。感谢 Horizon 团队提供优秀的开源引擎与移植指引。

<h2 align="center">开源协议</h2>

本项目沿用 Horizon 的协议，以 **[GNU LGPL, version 3 or later](LICENSE)** 开源；Horizon 迁移前合并的代码仍可按 [MIT licence](LICENSES/MIT.txt) 使用。第三方依赖保持各自的许可证，详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

<sub>NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT. Minecraft is a trademark of Mojang Synergies AB; its code and assets belong to Mojang and Microsoft under the [Minecraft EULA](https://www.minecraft.net/en-us/eula).</sub>
