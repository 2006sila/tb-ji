"""Drive only the benchmark process using Win32 window messages."""

import ctypes as c
from ctypes.wintypes import DWORD, HMENU, HWND, LPARAM, LPCWSTR, UINT, WPARAM
from time import monotonic, sleep

from smoke_windows import wait_for

user = c.WinDLL('user32', use_last_error=True)
user.FindWindowExW.argtypes = (HWND, HWND, LPCWSTR, LPCWSTR)
user.FindWindowExW.restype = HWND
user.GetWindowThreadProcessId.argtypes = (HWND, c.POINTER(DWORD))
user.IsWindowVisible.argtypes = (HWND,)
user.PostMessageW.argtypes = (HWND, UINT, WPARAM, LPARAM)
user.GetDlgItem.argtypes = (HWND, c.c_int)
user.GetDlgItem.restype = HWND
user.GetMenuItemCount.argtypes = (HMENU,)
user.GetMenuItemID.argtypes = (HMENU, c.c_int)
user.SendMessageTimeoutW.argtypes = (HWND, UINT, WPARAM, LPARAM, UINT, UINT, c.POINTER(WPARAM))
user.SendMessageTimeoutW.restype = LPARAM


def window(pid, name):
    hwnd = None
    owner = DWORD()
    while hwnd := user.FindWindowExW(None, hwnd, name, None):
        user.GetWindowThreadProcessId(hwnd, c.byref(owner))
        if owner.value == pid and user.IsWindowVisible(hwnd):
            return hwnd
    return None


def send(hwnd, message, wparam=0, lparam=0):
    result = WPARAM()
    if not user.SendMessageTimeoutW(hwnd, message, wparam, lparam, 2, 5000, result):
        raise c.WinError(c.get_last_error())
    return result.value


def measure_panel(process, pet, count):
    def wait(check, label):
        return wait_for(process, check, label, poll=0.002)

    start = monotonic()
    # Tray callback, WM_CONTEXTMENU. Select the settings command by ID.
    user.PostMessageW(pet, 0x800B, 0x7B, (950 << 16) | 350)
    popup = wait(lambda: window(process.pid, '#32768'), 'tray menu')
    menu = send(popup, 0x1E1)  # MN_GETHMENU
    index = [user.GetMenuItemID(menu, i) for i in range(user.GetMenuItemCount(menu))].index(8)
    user.PostMessageW(popup, 0x1E5, index, 0)  # MN_SELECTITEM
    sleep(0.04)
    user.PostMessageW(popup, 0x100, 13, 0)
    panel = wait(lambda: window(process.pid, 'TBJiNativeSettings'), 'settings')

    def item(control):
        return user.GetDlgItem(panel, control)

    def elapsed():
        send(panel, 0)  # Wait until the panel processes messages again.
        return round((monotonic() - start) * 1000, 2)

    settings = elapsed()
    start = monotonic()
    send(item(500), 0xF5)  # BM_CLICK
    wait(lambda: user.IsWindowVisible(item(501)) and send(item(501), 0x18B) == count, 'action list')
    listing = elapsed()
    start = monotonic()
    for query, expected in [('挥手', 1), ('', count)]:
        text = c.create_unicode_buffer(query)
        send(item(580), 12, 0, c.addressof(text))
        wait(lambda: send(item(501), 0x18B) == expected, f'{expected} results')
    search = elapsed()
    start = monotonic()
    send(item(1702), 0xF5)
    wait(lambda: user.IsWindowVisible(item(1710)), 'gallery')
    gallery = elapsed()
    start = monotonic()
    send(item(1720), 0xF5)
    label = c.create_unicode_buffer(128)
    wait(lambda: send(item(1718), 13, len(label), c.addressof(label)) and '2 /' in label.value,
         'second gallery page')
    page = elapsed()
    user.PostMessageW(panel, 0x10, 0, 0)
    wait(lambda: not user.IsWindowVisible(panel), 'settings close')
    return dict(settings_ms=settings, list_ms=listing, search_clear_ms=search,
                gallery_ms=gallery, page_ms=page)
