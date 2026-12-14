"""Process counters for the Windows x64 benchmark."""

import ctypes as c
from ctypes.wintypes import DWORD, HANDLE


class Memory(c.Structure):
    _fields_ = [('size', DWORD), ('faults', DWORD)] + [
        (name, c.c_size_t) for name in ('peak', 'working', 'peak_paged', 'paged',
                                       'peak_nonpaged', 'nonpaged', 'pagefile',
                                       'peak_pagefile', 'private')]


kernel = c.WinDLL('kernel32', use_last_error=True)
psapi = c.WinDLL('psapi', use_last_error=True)
user = c.WinDLL('user32', use_last_error=True)
kernel.OpenProcess.argtypes = (DWORD, c.c_int, DWORD)
kernel.OpenProcess.restype = HANDLE
kernel.CloseHandle.argtypes = (HANDLE,)
kernel.GetProcessTimes.argtypes = (HANDLE,) + (c.POINTER(c.c_uint64),) * 4
kernel.GetProcessHandleCount.argtypes = (HANDLE, c.POINTER(DWORD))
psapi.GetProcessMemoryInfo.argtypes = (HANDLE, c.POINTER(Memory), DWORD)
user.GetGuiResources.argtypes = (HANDLE, DWORD)


def sample(pid):
    process = kernel.OpenProcess(0x410, False, pid)  # QUERY_INFORMATION | VM_READ
    if not process:
        raise c.WinError(c.get_last_error())
    try:
        memory = Memory(c.sizeof(Memory))
        handles = DWORD()
        created, exited, system, application = (c.c_uint64() for _ in range(4))
        if not (kernel.GetProcessTimes(process, created, exited, system, application)
                and kernel.GetProcessHandleCount(process, handles)
                and psapi.GetProcessMemoryInfo(process, memory, memory.size)):
            raise c.WinError(c.get_last_error())
        result = dict(cpu_seconds=(system.value + application.value) / 10_000_000,
                      working_mib=round(memory.working / 1048576, 2),
                      private_mib=round(memory.private / 1048576, 2),
                      peak_working_mib=round(memory.peak / 1048576, 2), handles=handles.value)
        for flag, key in enumerate(('gdi', 'user')):
            c.set_last_error(0)
            result[key] = user.GetGuiResources(process, flag)
            if not result[key] and c.get_last_error():
                raise c.WinError(c.get_last_error())
        return result
    finally:
        kernel.CloseHandle(process)
