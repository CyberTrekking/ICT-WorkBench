// 占位编译单元：让纯头文件模块产出 .o（否则 Xcode 的 libtool 步会找不到产物）。
int ictwb_spike_uniffi_shim(void) { return 0; }
