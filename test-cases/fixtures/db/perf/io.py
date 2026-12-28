"""Observe only the parent benchmark, keeping sampling I/O outside its process."""
import ctypes as c
import sys

kernel = c.WinDLL("kernel32", use_last_error=True)
kernel.OpenProcess.restype = c.c_void_p
handle = c.c_void_p(kernel.OpenProcess(0x1000, False, int(sys.argv[1])))
if not handle.value:
    raise c.WinError(c.get_last_error())
try:
    while sys.stdin.buffer.read(1):
        counts = (c.c_uint64 * 6)()
        if not kernel.GetProcessIoCounters(handle, c.byref(counts)):
            raise c.WinError(c.get_last_error())
        sys.stdout.buffer.write(bytes(counts)[:24])
        sys.stdout.buffer.flush()
finally:
    kernel.CloseHandle(handle)
