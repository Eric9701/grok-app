# Tabularis sidecar

发布流程在打包前把无界面程序放到这里：`scripts/stage-tabularis-release.sh`。
本地 `scripts/build-local.sh` 也会在旁边已经有构建产物时复制一份。

目录里只有这份说明时，安装包不会带上数据库程序。安装或应用内升级之后，数据库页会报找不到 `tabularis`。
