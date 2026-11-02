# Windows x64 0.6.2 测试构建

> 此版本已重新编译，加入旧数据库升级兼容修复；最新记录见 [旧库升级修复报告](legacy-upgrade-0.6.2-fix.md)。本页下方为首次构建记录。

已将 package.json、Tauri 配置、Cargo.toml 和 Cargo.lock 中的应用版本统一为 0.6.2，使用当前工作区代码运行 `pnpm desktop:build:x64`，构建退出码为 0。产物包含此前完成的数据库权威读写及恢复修复。

产物位于 `.tools/releases/v0.6.2/`：

- `NekoBox_0.6.2_x64-setup.exe`：安装包。
- `NekoBox_0.6.2_x64-portable.zip`：便携包。
- `NekoBox_0.6.2_x64-setup.exe.sig`：Tauri 更新签名。
- `SHA256SUMS.txt`：上述文件的校验值。

核对通过：四处应用版本一致；程序 PE 为 AMD64/PE32+，版本资源为 0.6.2.0；便携 ZIP 完整、内部程序与本次编译文件一致，未包含 data 目录或个人 SQLite 数据库；三个发行文件的 SHA-256 均匹配。

构建包含前端类型检查及生产构建。Windows 链接器有 LNK4099 调试信息提示，发行构建和打包成功。该结果为 macOS 交叉编译验证，未在原生 Windows 上运行，未进行 Authenticode 签名或公开上传。本次仅构建 x64，未生成需要两个架构的自动更新清单。

[构建日志](validation/windows-x64-0.6.2/build.log)；[产物验证记录](validation/windows-x64-0.6.2/artifact-verification.json)。
