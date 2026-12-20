# 子仓库开发与集成

## 新检出与已有检出

```sh
git clone --recurse-submodules https://github.com/aiaimimi0920/Mot.git
```

已有检出在保存好主仓库和子仓库的本地修改后，可以：

```sh
git pull --ff-only
git submodule sync --recursive
git submodule update --init --recursive
```

如果存在冲突、未提交修改或本地与远程分叉，先检查，不使用 `--force`、`reset --hard` 或清理命令绕过。

## 子项目独立开发

普通 `git submodule update` 会将子仓库检出到主仓库固定提交，可能处于 detached HEAD。这是可复现检出，不是开发分支。

开始开发前检查 `git status`，在确认工作状态后切换或创建自己的分支，再在该子仓库提交、推送。子项目也可以在别处独立 clone，不必检出整个 Mot。

## 发布集成版本

1. 在相关子仓库完成提交与推送，记录 SHA。
2. 将主仓库中的对应子模块定位到已发布 SHA。
3. 在主仓库执行 `git diff --submodule`，确认引用变动。
4. 将子模块路径加入暂存区，提交并推送主仓库。

`.gitmodules` 描述路径和远程地址；真正固定的版本是主仓库树中 mode `160000` 的 gitlink。没有配置自动追随分支，不默认将各子项目最新提交当作兼容组合。

## Talk 基础语音服务

**Talk 不属于子模块。** `Talk/` 是 Mot 主仓库直接管理的普通源码目录，
与 Mot 的调用代码一起开发、测试、提交和评审，不再维护另一条分支或更新 gitlink。
初始源码来源为 Talk 提交 `e37d183a3c1cd4a3783218c127bacf4807a46276`；
该 SHA 仅是导入溯源，后续版本以 Mot 提交为准。

```powershell
# 在 Mot 根目录执行；应列出普通文件，而不是 mode 160000 的 Talk gitlink。
git ls-files --stage -- Talk
cargo metadata --manifest-path Talk/Cargo.toml --no-deps --locked --offline
```

原 Neuro/Talk 开发目录及其未提交改动保留，不自动迁移、同步或覆盖。
后续 Mot/Talk 功能以本仓库为唯一开发入口；旧目录仅用于已有工作的核对和显式迁入，
不作为第二个同步开发源。本次不复制旧目录的缓存、模型或凭据，
不更换安装版 worker、模型路径或语音时序。
来源、保全边界和复跑命令见 [Talk 合仓说明](../Talk/docs/MOT_SOURCE_IMPORT.md)；
职责和当前未完成项见 [基础语音服务](VOICE_SERVICE.md)。

当前初始组合仅表示结构迁移完成，不表示客户端与插件已经通过运行联调。
