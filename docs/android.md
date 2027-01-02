# Android 应用

`tools/build_android.py` 把游戏打成两个安装包：`LF2 Kate.apk` 含凯特三个模式，`LF2 NTSD.apk` 只有 NTSD 2.4。游戏文件装在包里，手机上不用另外准备什么，两个应用可以并存。需要 Android 8.0 以上的 64 位手机，显卡支持 Vulkan 或 OpenGL ES 3.0。

用触屏、手柄或键盘都能操作，见[用触屏玩](../README.md#用触屏玩)和[用手柄玩](../README.md#用手柄玩)。**触屏按键和桌面端共用一份，还没有在 Android 上验证过**，拿不准时先接手柄。

安装包含有游戏素材，只给有权使用这些文件的人，不进仓库，也不上传到公开的地方。

## 打包

先准备这些工具，版本是实际用过的：

| 工具 | 版本 | 说明 |
| --- | --- | --- |
| JDK | 21 | `JAVA_HOME` 指向它 |
| Android SDK | 平台 36，构建工具 36.0.0 | 装好后让 `ANDROID_HOME` 指向它 |
| Android NDK | 28.2.13676358 | `ANDROID_NDK_HOME` 指向它，通常在 `$ANDROID_HOME/ndk/` 下 |
| Gradle | 9.9.4 | 放进 `PATH`，仓库里没有它的包装脚本 |
| cargo-ndk | 4.1.2 | `cargo install cargo-ndk --locked` |
| Rust 目标 | `aarch64-linux-android` | `rustup target add aarch64-linux-android`，给电脑上的模拟器还要 `x86_64-linux-android` |

再[打包本地资源](../README.md#3-打包本地资源)，然后运行：

```bash
python tools/build_android.py
```

结果在 `target/android/`。首次要下载 Gradle 的依赖并编译全部 Rust 代码，几分钟到十几分钟，之后快得多。

| 参数 | 含义 |
| --- | --- |
| `--apps <应用…>` | 只打其中一个：`lf2` 是 LF2 Kate，`ntsd` 是 LF2 NTSD |
| `--abis <处理器…>` | 默认只有手机用的 `arm64-v8a`。给 PC 上的模拟器加上 `x86_64` |
| `--dist <目录>`、`--out <目录>` | 资源从哪里来，安装包放到哪里 |
| `--icons <目录>` | 用别处做好的图标，见[应用图标](resources.md#应用图标)。没有图标时照常打包，显示系统默认图标 |
| `--jobs <数目>` | 同时编译几份，内存小的电脑上用 |
| `--check` | 不打包，只对 Android 部分运行 clippy。别的系统编译不到这些代码 |

安装包用这台电脑的调试密钥签名，密钥在 `~/.android/debug.keystore`（设了 `ANDROID_USER_HOME` 时在那里）。换一台电脑打的包签名不同，要先卸载旧的才能安装，键位和联机得到的文件会一起清掉。想避免的话，把这个文件也带过去。

## 安装

把安装包传到手机上点开，按系统的提示允许安装。手机连着电脑并打开 USB 调试时也可以用：

```bash
adb install -r "target/android/LF2 Kate.apk"
```

第一次打开时会先解出游戏文件，几秒到十几秒，要用掉大约 50 MB 空间。以后更新应用，游戏文件没变就不用再解。

## 怎样工作

- `crates/lf2-android` 是应用加载的动态库，把桌面端（`crates/lf2-desktop`）放进 Android 的窗口里运行。只有 Android 才编译它的内容，在别的系统上它是空的。
- `android/` 是 Gradle 工程。`StartActivity` 解出游戏文件、问玩哪个版本，`PlayActivity` 运行游戏，并把返回键、手柄和输入的文字告诉它。两边的对应关系写在 `Native.kt` 和 `crates/lf2-android/src/activity.rs`。
- 手柄按钮在 Android 里的编号由 `crates/lf2-desktop/src/android_pads.rs` 换成游戏用的编号，这部分在任何系统上都能测试。
- 键位等设置、联机得到的文件都在应用自己的目录里，别的应用看不到，卸载时一起删除。

| 操作 | 结果 |
| --- | --- |
| 返回键 | 等同 `Esc`。对局中先暂停，再按一次结束对局。在标题画面切到后台 |
| 切到后台、锁屏 | 游戏和声音停住，回来时接着玩。联机时同房的人会看到你掉线 |
| 对局中不碰屏幕 | 屏幕保持常亮，在菜单里则按系统的设置变暗 |
| 在标题画面按 `Esc` 或手柄的防御键 | 退出应用 |

## 看日志

游戏打印的内容在系统日志里，标签是 `RustStdoutStderr`：

```bash
adb logcat -s RustStdoutStderr AndroidRuntime:E
```

启动时会写出用的是哪块显卡、走 Vulkan 还是 OpenGL ES，以及声音有没有打开。
