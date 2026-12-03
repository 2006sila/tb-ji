#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <dwrite_3.h>
#include <wrl/client.h>
#include <cstring>
#include <limits>

namespace {
using Microsoft::WRL::ComPtr;

HRESULT get_font_face(IDWriteFactory5 *factory, const void *bytes, UINT32 size, LOGFONTW *font) {
    ComPtr<IDWriteInMemoryFontFileLoader> loader;
    HRESULT status = factory->CreateInMemoryFontFileLoader(&loader);
    if (FAILED(status)) return status;
    status = factory->RegisterFontFileLoader(loader.Get());
    if (FAILED(status)) return status;

    status = [&] {
        ComPtr<IDWriteFontFile> file;
        HRESULT result = loader->CreateInMemoryFontFileReference(factory, bytes, size, nullptr, &file);
        if (FAILED(result)) return result;
        ComPtr<IDWriteFontFaceReference> reference;
        result = factory->CreateFontFaceReference(file.Get(), 0, DWRITE_FONT_SIMULATIONS_NONE, &reference);
        if (FAILED(result)) return result;
        ComPtr<IDWriteFontFace3> face;
        result = reference->CreateFontFace(&face);
        if (FAILED(result)) return result;
        ComPtr<IDWriteGdiInterop> interop;
        result = factory->GetGdiInterop(&interop);
        if (FAILED(result)) return result;
        ComPtr<IDWriteGdiInterop1> extended_interop;
        result = interop.As(&extended_interop);
        if (FAILED(result)) return result;
        return extended_interop->ConvertFontFaceToLOGFONT(face.Get(), font);
    }();
    factory->UnregisterFontFileLoader(loader.Get());
    return status;
}

HRESULT register_font(IDWriteFactory5 *factory, const void *bytes, UINT32 size, LOGFONTW *font,
                      HANDLE *resource) {
    const HRESULT status = get_font_face(factory, bytes, size, font);
    if (FAILED(status)) return status;
    DWORD count = 0;
    *resource = AddFontMemResourceEx(const_cast<void *>(bytes), size, nullptr, &count);
    // GDI does not supply GetLastError information for this call.
    return *resource ? S_OK : DWRITE_E_FILEFORMAT;
}
} // namespace

extern "C" HRESULT tbji_font_register(const void *bytes, UINT32 size, LOGFONTW *font, HANDLE *resource) {
    ComPtr<IDWriteFactory5> factory;
    HRESULT status = DWriteCreateFactory(DWRITE_FACTORY_TYPE_ISOLATED, __uuidof(IDWriteFactory5),
                                        reinterpret_cast<IUnknown **>(factory.GetAddressOf()));
    if (FAILED(status)) return status;

    const auto container = factory->AnalyzeContainerType(bytes, size);
    if (container == DWRITE_CONTAINER_TYPE_UNKNOWN) {
        return register_font(factory.Get(), bytes, size, font, resource);
    }

    ComPtr<IDWriteFontFileStream> stream;
    status = factory->UnpackFontFile(container, bytes, size, &stream);
    if (FAILED(status)) return status;
    UINT64 length = 0;
    status = stream->GetFileSize(&length);
    if (FAILED(status)) return status;
    if (length > 64ull * 1024 * 1024) return HRESULT_FROM_WIN32(ERROR_FILE_TOO_LARGE);
    const void *unpacked = nullptr;
    void *context = nullptr;
    status = stream->ReadFileFragment(&unpacked, 0, length, &context);
    if (FAILED(status)) return status;
    status = register_font(factory.Get(), unpacked, static_cast<UINT32>(length), font, resource);
    stream->ReleaseFileFragment(context);
    return status;
}
