// 占位编译单元：让纯头文件模块产出 .o（否则链接步会找不到产物）。
int ictwb_ffi_shim(void) { return 0; }