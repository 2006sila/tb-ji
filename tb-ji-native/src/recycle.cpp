#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <ole2.h>
#include <shellapi.h>
#include <shobjidl.h>
#include <wrl/implements.h>

namespace {
using Microsoft::WRL::ClassicCom;
using Microsoft::WRL::ComPtr;
using Microsoft::WRL::Make;
using Microsoft::WRL::RuntimeClass;
using Microsoft::WRL::RuntimeClassFlags;

using Receive = int (*)(void *, HDROP);

class DropTarget final : public RuntimeClass<RuntimeClassFlags<ClassicCom>, IDropTarget> {
public:
    DropTarget(HWND window, Receive receive, void *context)
        : window(window), receive(receive), context(context) {}

    HRESULT STDMETHODCALLTYPE DragEnter(IDataObject *data, DWORD, POINTL, DWORD *effect) override {
        // Read the payload once. DragOver only re-derives the preview from it.
        items = count_files(data);
        return DragOver(0, {}, effect);
    }

    HRESULT STDMETHODCALLTYPE DragOver(DWORD, POINTL, DWORD *effect) override {
        // COPY tells the source to keep ownership. TB Ji performs the recycle itself.
        const DWORD accepted = enabled && items != 0 ? *effect & DROPEFFECT_COPY : DROPEFFECT_NONE;
        *effect = accepted;
        set_preview(accepted != DROPEFFECT_NONE ? items : 0);
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE DragLeave() override {
        items = 0;
        set_preview(0);
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE Drop(IDataObject *data, DWORD, POINTL, DWORD *effect) override {
        const bool accepts = enabled && items != 0 && (*effect & DROPEFFECT_COPY);
        items = 0;
        set_preview(0);
        *effect = DROPEFFECT_NONE;
        if (!accepts) return S_OK;

        FORMATETC format = file_format();
        STGMEDIUM medium{};
        const HRESULT result = data->GetData(&format, &medium);
        if (FAILED(result)) return result;
        const bool queued = enabled && receive(context, static_cast<HDROP>(medium.hGlobal));
        ReleaseStgMedium(&medium);
        if (queued) {
            *effect = DROPEFFECT_COPY;
            PostMessageW(window, WM_NULL, 0, 0);
        }
        return S_OK;
    }

    const HWND window;
    unsigned preview = 0;

    void enable(bool value) {
        enabled = value;
        if (!enabled) {
            // A disabled target cannot accept the drop, so its hint must vanish too.
            set_preview(0);
        }
    }

private:
    static FORMATETC file_format() {
        return {CF_HDROP, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL};
    }

    static unsigned count_files(IDataObject *data) {
        FORMATETC format = file_format();
        if (data->QueryGetData(&format) != S_OK) return 0;
        STGMEDIUM medium{};
        if (FAILED(data->GetData(&format, &medium))) return 0;
        const unsigned count =
            DragQueryFileW(static_cast<HDROP>(medium.hGlobal), 0xFFFFFFFF, nullptr, 0);
        ReleaseStgMedium(&medium);
        return count;
    }

    void set_preview(unsigned count) {
        if (preview == count) return;
        preview = count;
        PostMessageW(window, WM_NULL, 0, 0);
    }

    const Receive receive;
    void *const context;
    bool enabled = false;
    unsigned items = 0;
};

class RecycleOnly final : public RuntimeClass<RuntimeClassFlags<ClassicCom>, IFileOperationProgressSink> {
public:
    HRESULT STDMETHODCALLTYPE PreDeleteItem(DWORD flags, IShellItem *) override {
        // The shell can clear the recycle flag when it would permanently delete an item.
        return flags & TSF_DELETE_RECYCLE_IF_POSSIBLE ? S_OK : HRESULT_FROM_WIN32(ERROR_NOT_SUPPORTED);
    }

    HRESULT STDMETHODCALLTYPE PostDeleteItem(DWORD, IShellItem *, HRESULT status, IShellItem *recycled) override {
        result = FAILED(status) ? status : recycled ? S_OK : HRESULT_FROM_WIN32(ERROR_CANCELLED);
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE StartOperations() override { return S_OK; }
    HRESULT STDMETHODCALLTYPE FinishOperations(HRESULT) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE PreRenameItem(DWORD, IShellItem *, LPCWSTR) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE PostRenameItem(DWORD, IShellItem *, LPCWSTR, HRESULT, IShellItem *) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE PreMoveItem(DWORD, IShellItem *, IShellItem *, LPCWSTR) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE PostMoveItem(DWORD, IShellItem *, IShellItem *, LPCWSTR, HRESULT, IShellItem *) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE PreCopyItem(DWORD, IShellItem *, IShellItem *, LPCWSTR) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE PostCopyItem(DWORD, IShellItem *, IShellItem *, LPCWSTR, HRESULT, IShellItem *) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE PreNewItem(DWORD, IShellItem *, LPCWSTR) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE PostNewItem(DWORD, IShellItem *, LPCWSTR, LPCWSTR, DWORD, HRESULT, IShellItem *) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE UpdateProgress(UINT, UINT) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE ResetTimer() override { return S_OK; }
    HRESULT STDMETHODCALLTYPE PauseTimer() override { return S_OK; }
    HRESULT STDMETHODCALLTYPE ResumeTimer() override { return S_OK; }

    HRESULT result = HRESULT_FROM_WIN32(ERROR_CANCELLED);
};
} // namespace

extern "C" HRESULT tbji_recycle_register(HWND window, Receive receive, void *context, void **out) {
    const HRESULT initialized = OleInitialize(nullptr);
    if (FAILED(initialized)) return initialized;

    auto target = Make<DropTarget>(window, receive, context);
    const HRESULT registered = target ? RegisterDragDrop(window, target.Get()) : E_OUTOFMEMORY;
    if (FAILED(registered)) {
        target.Reset();
        OleUninitialize();
        return registered;
    }
    *out = target.Detach();
    return S_OK;
}

extern "C" void tbji_recycle_enable(void *handle, int enabled) {
    static_cast<DropTarget *>(handle)->enable(enabled != 0);
}

// Zero while no enabled drag currently accepts CF_HDROP with DROPEFFECT_COPY.
extern "C" int tbji_recycle_preview(void *handle) {
    return static_cast<int>(static_cast<DropTarget *>(handle)->preview);
}

extern "C" void tbji_recycle_unregister(void *handle) {
    auto *target = static_cast<DropTarget *>(handle);
    target->enable(false);
    RevokeDragDrop(target->window);
    target->Release();
    OleUninitialize();
}

// Confirmed batches run on their own worker thread; the shell item factory and
// IFileOperation need COM initialized on that thread.
extern "C" HRESULT tbji_recycle_thread_init() {
    return CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
}

extern "C" void tbji_recycle_thread_uninit() {
    CoUninitialize();
}

extern "C" HRESULT tbji_recycle_item(PCWSTR path) {
    const wchar_t drive[] = {path[0], L':', L'\\', L'\0'};
    if (GetDriveTypeW(drive) == DRIVE_REMOTE) return HRESULT_FROM_WIN32(ERROR_NOT_SUPPORTED);
    if (GetFileAttributesW(path) == INVALID_FILE_ATTRIBUTES) return HRESULT_FROM_WIN32(GetLastError());

    ComPtr<IShellItem> item;
    HRESULT result = SHCreateItemFromParsingName(path, nullptr, IID_PPV_ARGS(&item));
    if (FAILED(result)) return result;

    ComPtr<IFileOperation> operation;
    result = CoCreateInstance(CLSID_FileOperation, nullptr, CLSCTX_INPROC_SERVER,
                              IID_PPV_ARGS(&operation));
    if (FAILED(result)) return result;
    result = operation->SetOperationFlags(FOFX_RECYCLEONDELETE | FOFX_ADDUNDORECORD |
                                         FOF_NO_CONNECTED_ELEMENTS | FOF_NO_UI);
    if (FAILED(result)) return result;

    auto sink = Make<RecycleOnly>();
    if (!sink) return E_OUTOFMEMORY;
    result = operation->DeleteItem(item.Get(), sink.Get());
    if (FAILED(result)) return result;
    result = operation->PerformOperations();
    if (FAILED(result)) return result;

    BOOL aborted = FALSE;
    result = operation->GetAnyOperationsAborted(&aborted);
    if (FAILED(result)) return result;
    return aborted ? HRESULT_FROM_WIN32(ERROR_CANCELLED) : sink->result;
}
