//! DLL and symbol classification into supported import operations.

use super::string_locale::CrtAsciiClass;
use crate::x64::callbacks::msvc_udt_by_value_return_import;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::x64) enum GpuImportLibrary {
    OpenCl,
    Cuda,
    DirectX,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::x64) enum OpenClBridgeSymbol {
    CreateProgramWithSource,
    BuildProgram,
    CreateKernel,
    SetKernelArg,
    EnqueueNdRangeKernel,
    ReleaseKernel,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::x64) enum LegacyWin64Import {
    Malloc,
    Realloc,
    Calloc,
    Free,
    CrtStrdup,
    CrtStricmp,
    CrtWcstombs,
    CrtIsSpace,
    CrtIsAlnum,
    CrtAsciiClass(CrtAsciiClass),
    CrtToLower,
    CrtToUpper,
    AlignedMalloc,
    AlignedFree,
    CallNewHandler,
    Strncpy,
    Memset,
    MemoryCopy,
    MemChr,
    StrStr,
    CrtAsctime,
    CrtCtime64,
    CrtLocaltime64,
    CrtFtime64,
    CrtTime64,
    StrCmp,
    StrNCmp,
    StrLen,
    StrCpy,
    StrCat,
    StrNCat,
    StrChr,
    StrRChr,
    Atoi,
    Strtol,
    Strtoul,
    Strtod,
    Strtof,
    SetNamedSecurityInfoA,
    SetEntriesInAclA,
    IsValidAcl,
    InitializeAcl,
    CreateDirectoryA,
    CreateDirectoryW,
    SetFileAttributesA,
    AreFileApisAnsi,
    GlobalMemoryStatusEx,
    InitOnceBeginInitialize,
    InitOnceComplete,
    InitOnceInitialize,
    GetVolumeInformationA,
    Errno,
    GetHostByName,
    GetAdaptersAddresses,
    GetAdaptersInfo,
    GetAddrInfo,
    FreeAddrInfo,
    InetNtop,
    ExitThread,
    CoCreateInstance,
    CoInitializeSecurity,
    CoInitializeEx,
    CoUninitialize,
    ShellExecuteA,
    GetFileAttributesExA,
    GetFileAttributesExW,
    Rename,
    Stat64i32,
    Wstat64i32,
    Fullpath,
    AddAccessAllowedAceEx,
    LocalFree,
    AllocateAndInitializeSid,
    CreateWellKnownSid,
    FreeSid,
    RegSetValueExA,
    RegQueryValueExA,
    RegCreateKeyExA,
    RegOpenKeyExA,
    RegCloseKey,
    MemCmp,
    StdioVsnprintfS,
    StdioVsscanf,
    StdioVsprintfS,
    StdioVsprintf,
    EncodePointer,
    DecodePointer,
    CrtLocaleNames,
    CrtLocaleConv,
    CrtCreateLocale,
    CrtFreeLocale,
    CrtPctype,
    CrtMbCurMax,
    CrtLocaleCodePage,
    CrtLocaleCollateCodePage,
    CrtSetLocale(bool),
    CrtLocaleLock,
    CrtLocaleUnlock,
    CrtTimeNames(bool),
    CrtWideTimeNames(bool),
    CrtTimeLocaleNames,
    StreamBufferPointers,
    AcRtIobFunc,
    Fgetc,
    Ungetc,
    Fgets,
    Fflush,
    Fwrite,
    Fread,
    Feof,
    Ferror,
    LockFile,
    UnlockFile,
    Fclose,
    Fseeki64,
    Ftelli64,
    Fsetpos,
    Fgetpos,
    Rewind,
    CrtOpen(bool),
    CrtRead,
    CrtClose,
    CrtLseek64,
    CrtSetMode,
    Fopen,
    Fsopen,
    Wfopen,
    Wfsopen,
    Strerror,
    FopenS,
    CrtSrand,
    CrtRand,
    MbsuprS,
    DupenvS,
    StrcatS,
    StrcpyS,
    StrncpyS,
    CrtStrnicmpLocale,
    MsvcpLockitCtor,
    MsvcpLockitDtor,
    MsvcpMutexInit,
    MsvcpMutexLock,
    MsvcpMutexUnlock,
    MsvcpMutexDestroy,
    MsvcpHardwareConcurrency,
    MsvcpCodecvtIn,
    MsvcpCodecvtOut,
    ShGetFolderPathA,
    ShGetSpecialFolderPathA,
    MsvcpExceptionPtrCreate,
    MsvcpExceptionPtrCopy,
    MsvcpExceptionPtrAssign,
    MsvcpExceptionPtrDestroy,
    MsvcpExceptionPtrCurrentException,
    MsvcpExceptionPtrRethrow,
    VcruntimeExceptionCopy,
    VcruntimeExceptionDestroy,
    UncaughtExceptions,
    CxxThrowException,
    RtDynamicCast,
    Atan2F,
    CopySign,
    Cos,
    CosF,
    Ceil,
    CeilF,
    Exp,
    ExpF,
    Floor,
    FloorF,
    FmodF,
    FdClass,
    DClass,
    LRound,
    LRoundF,
    Log,
    Log2F,
    Round,
    RoundF,
    PowF,
    Pow,
    Sin,
    SinF,
    OmpGetMaxThreads,
    OmpSetDynamic,
    VcompSetNumThreads,
    VcompFork,
    VcompForDynamicInit,
    VcompForDynamicNext,
    VcompForStaticSimpleInit,
    VcompNoOp,
    GetSystemTimeAsFileTime,
    GetSystemInfo,
    Beep,
    VerifyVersionInfoA,
    VerSetConditionMask,
    GetVersion,
    GetVersionExA,
    GetSystemMetrics,
    SetWindowsHookExA,
    UnhookWindowsHookEx,
    CallNextHookEx,
    SetTimer,
    KillTimer,
    MessageBox(bool),
    GetUserNameA,
    GetUserNameW,
    GetHostname,
    GetStartupInfoW,
    RtlCaptureContext,
    GetStdHandle,
    GetConsoleMode,
    GetFileType,
    CreateFileW,
    CreateFileA,
    WsPrintfA,
    ReadFile,
    GetFileSizeEx,
    GetFileInformationByHandle,
    SetFilePointerEx,
    FindFirstFileA,
    FindNextFileA,
    FindClose,
    FindFirstFileExW,
    CreateThread,
    CrtBeginThreadEx,
    NtWriteFile,
    WakeByAddressAll,
    WakeByAddressSingle,
    WaitOnAddress,
    CreateSemaphoreA,
    ReleaseSemaphore,
    CreateMutexA,
    ReleaseMutex,
    CreateEventA,
    CreateEventW,
    OpenEventA,
    OpenEventW,
    SetEvent,
    ResetEvent,
    WaitForSingleObject,
    WaitForSingleObjectEx,
    CloseHandle,
    GetProcessAffinityMask,
    GetCurrentProcess,
    GetCurrentThread,
    SetThreadStackGuarantee,
    SwitchToThread,
    ResumeThread,
    GetCommandLineA,
    GetCommandLineW,
    GetACP,
    GetSystemDefaultLCID,
    GetCPInfo,
    IsDebuggerPresent,
    IsProcessorFeaturePresent,
    OutputDebugStringA,
    GetCurrentThreadId,
    GetCurrentProcessId,
    QueryPerformanceCounter,
    QueryPerformanceFrequency,
    GetEnvironmentVariableA,
    GetEnvironmentVariableW,
    GetEnvironmentStringsW,
    FreeEnvironmentStringsW,
    WideCharToMultiByte,
    MultiByteToWideChar,
    GetStringTypeW,
    LCMapStringW,
    GetLastError,
    SetLastError,
    FormatMessageA,
    SetThreadErrorMode,
    LoadLibraryExA,
    LoadLibraryA,
    LoadLibraryExW,
    FreeLibrary,
    FlsAlloc,
    FlsGetValue,
    FlsSetValue,
    FlsFree,
    TlsAlloc,
    TlsGetValue,
    TlsSetValue,
    TlsFree,
    ExplicitMsvcRuntimeZero,
    CrtInitterm,
    CrtInittermE,
    CrtInitializeOnexitTable,
    CrtRegisterOnexitFunction,
    CrtExecuteOnexitTable,
    CrtSetTerminate,
    CrtPutenv,
    CrtPutenvS,
    CrtGetenv,
    CrtWgetenv,
    CrtWenviron,
    InitializeCriticalSection,
    InitializeCriticalSectionAndSpinCount,
    InitializeCriticalSectionEx,
    EnterCriticalSection,
    LeaveCriticalSection,
    DeleteCriticalSection,
    SetSecurityDescriptorDacl,
    InitializeSecurityDescriptor,
    InitializeSrwLock,
    AcquireSrwLockExclusive,
    TryAcquireSrwLockExclusive,
    ReleaseSrwLockExclusive,
    InitializeConditionVariable,
    SleepConditionVariableSrw,
    WakeConditionVariable,
    WakeAllConditionVariable,
    ExpandEnvironmentStringsA,
    GetModuleHandleA,
    GetModuleHandleW,
    GetModuleHandleExA,
    GetModuleHandleExW,
    GetModuleFileNameW,
    LoadLibraryW,
    GetProcAddress,
    InitializeSListHead,
    DisableThreadLibraryCalls,
    ProcessPrng,
    GetProcessHeap,
    HeapAlloc,
    HeapFree,
    HeapReAlloc,
    HeapCreate,
    HeapDestroy,
    WsaStartup,
    WsaCleanup,
    RtlPcToFileHeader,
    RaiseException,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::x64) enum Win64ImportDispatch {
    LegacyImplemented(LegacyWin64Import),
    OpenClBridge(OpenClBridgeSymbol),
    UnsupportedGpuLibrary(GpuImportLibrary),
    UnsupportedLegacyImport,
    UnsupportedVcomp,
}

// Keep CUDA classification on explicit DLL names and versioned family stems.
// A broad `cu*`/`nv*` rule would turn unrelated imports into GPU traps.
const EXACT_CUDA_DLLS: &[&str] = &[
    "cuda.dll",
    "nvcuda.dll",
    "nvjitlink.dll",
    "nvfatbin.dll",
    "nvblas.dll",
    "cupti.dll",
];

const VERSIONED_CUDA_DLL_FAMILIES: &[&str] = &["nvjitlink", "nvfatbin"];

const VERSIONED_CUDA_64_DLL_FAMILIES: &[&str] = &[
    "cudart",
    "nvrtc",
    "nvrtc-builtins",
    "cublas",
    "cublaslt",
    "cufft",
    "cufftw",
    "curand",
    "cusolver",
    "cusolvermg",
    "cusparse",
    "nvjpeg",
    "nvtoolsext",
    "cupti",
    "nvvm",
    "nvblas",
];

const VERSIONED_NPP_64_DLL_FAMILIES: &[&str] = &[
    "npp", "nppi", "nppc", "nppial", "nppicc", "nppicom", "nppidei", "nppif", "nppig", "nppim",
    "nppist", "nppisu", "nppitc", "npps",
];

pub(in crate::x64) fn normalize_import_library_name(library: &str) -> String {
    library
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn version_suffix_is_numeric(version: &str) -> bool {
    !version.is_empty()
        && version
            .split(['_', '.'])
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn cuda_64_version_suffix<'a>(library: &'a str, family: &str) -> Option<&'a str> {
    library
        .strip_suffix(".dll")?
        .strip_prefix(family)?
        .strip_prefix("64_")
}

fn is_versioned_cuda_dll(library: &str, family: &str) -> bool {
    cuda_64_version_suffix(library, family).is_some_and(version_suffix_is_numeric)
}

fn is_versioned_cuda_alt_dll(library: &str, family: &str) -> bool {
    cuda_64_version_suffix(library, family)
        .and_then(|version| version.strip_suffix(".alt"))
        .is_some_and(version_suffix_is_numeric)
}

fn is_versioned_cuda_dll_without_arch(library: &str, family: &str) -> bool {
    library
        .strip_suffix(".dll")
        .and_then(|stem| stem.strip_prefix(family))
        .and_then(|suffix| suffix.strip_prefix('_'))
        .is_some_and(version_suffix_is_numeric)
}

fn is_versioned_cudnn_dll(library: &str) -> bool {
    if is_versioned_cuda_dll(library, "cudnn") {
        return true;
    }
    let Some(stem) = library.strip_suffix(".dll") else {
        return false;
    };
    let Some(component_and_version) = stem.strip_prefix("cudnn_") else {
        return false;
    };
    let Some((component, version)) = component_and_version.rsplit_once("64_") else {
        return false;
    };
    !component.is_empty()
        && component
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        && version_suffix_is_numeric(version)
}

fn classify_gpu_import_library(library: &str) -> Option<GpuImportLibrary> {
    let library = normalize_import_library_name(library);
    if library == "opencl.dll" {
        return Some(GpuImportLibrary::OpenCl);
    }
    if EXACT_CUDA_DLLS.contains(&library.as_str())
        || VERSIONED_CUDA_DLL_FAMILIES
            .iter()
            .any(|family| is_versioned_cuda_dll_without_arch(&library, family))
        || VERSIONED_CUDA_64_DLL_FAMILIES
            .iter()
            .any(|family| is_versioned_cuda_dll(&library, family))
        || VERSIONED_NPP_64_DLL_FAMILIES
            .iter()
            .any(|family| is_versioned_cuda_dll(&library, family))
        || is_versioned_cuda_alt_dll(&library, "nvrtc")
        || is_versioned_cudnn_dll(&library)
    {
        return Some(GpuImportLibrary::Cuda);
    }
    if matches!(
        library.as_str(),
        "d3d9.dll"
            | "d3d10.dll"
            | "d3d10_1.dll"
            | "d3d11.dll"
            | "d3d12.dll"
            | "dxgi.dll"
            | "dxcore.dll"
            | "dxcompiler.dll"
            | "dxil.dll"
            | "directml.dll"
    ) || (library.starts_with("d3dcompiler_") && library.ends_with(".dll"))
    {
        return Some(GpuImportLibrary::DirectX);
    }
    None
}

fn opencl_bridge_symbol(symbol: &str) -> Option<OpenClBridgeSymbol> {
    match symbol {
        "clCreateProgramWithSource" => Some(OpenClBridgeSymbol::CreateProgramWithSource),
        "clBuildProgram" => Some(OpenClBridgeSymbol::BuildProgram),
        "clCreateKernel" => Some(OpenClBridgeSymbol::CreateKernel),
        "clSetKernelArg" => Some(OpenClBridgeSymbol::SetKernelArg),
        "clEnqueueNDRangeKernel" => Some(OpenClBridgeSymbol::EnqueueNdRangeKernel),
        "clReleaseKernel" => Some(OpenClBridgeSymbol::ReleaseKernel),
        _ => None,
    }
}

pub(in crate::x64) fn dispatch_win64_import(library: &str, symbol: &str) -> Win64ImportDispatch {
    // GPU libraries take precedence over legacy symbol-only emulation. This
    // prevents, for example, opencl.dll!malloc from accidentally receiving the
    // CRT allocator solely because its export name happens to match.
    let normalized_library = normalize_import_library_name(library);
    match classify_gpu_import_library(&normalized_library) {
        Some(GpuImportLibrary::OpenCl) => {
            return opencl_bridge_symbol(symbol)
                .map(Win64ImportDispatch::OpenClBridge)
                .unwrap_or(Win64ImportDispatch::UnsupportedGpuLibrary(
                    GpuImportLibrary::OpenCl,
                ));
        }
        Some(library) => return Win64ImportDispatch::UnsupportedGpuLibrary(library),
        None => {}
    }
    let legacy = match (normalized_library.as_str(), symbol) {
        ("msvcp140.dll", "_Thrd_id") => LegacyWin64Import::GetCurrentThreadId,
        (_, "_Thrd_id") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("msvcp140.dll", "??0_Lockit@std@@QEAA@H@Z") => LegacyWin64Import::MsvcpLockitCtor,
        ("msvcp140.dll", "??1_Lockit@std@@QEAA@XZ") => LegacyWin64Import::MsvcpLockitDtor,
        (
            "msvcp140.dll",
            "?in@?$codecvt@_WDU_Mbstatet@@@std@@QEBAHAEAU_Mbstatet@@PEBD1AEAPEBDPEA_W3AEAPEA_W@Z",
        ) => LegacyWin64Import::MsvcpCodecvtIn,
        (
            "msvcp140.dll",
            "?out@?$codecvt@_WDU_Mbstatet@@@std@@QEBAHAEAU_Mbstatet@@PEB_W1AEAPEB_WPEAD3AEAPEAD@Z",
        ) => LegacyWin64Import::MsvcpCodecvtOut,
        ("advapi32.dll", "SetSecurityDescriptorDacl") => {
            LegacyWin64Import::SetSecurityDescriptorDacl
        }
        (_, "SetSecurityDescriptorDacl") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("advapi32.dll", "InitializeSecurityDescriptor") => {
            LegacyWin64Import::InitializeSecurityDescriptor
        }
        (_, "InitializeSecurityDescriptor") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-sysinfo-l1-1-0.dll", "GetSystemTimeAsFileTime") => {
            LegacyWin64Import::GetSystemTimeAsFileTime
        }
        ("kernel32.dll", "GetSystemInfo") => LegacyWin64Import::GetSystemInfo,
        (_, "GetSystemInfo") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "kernelbase.dll", "Beep") => LegacyWin64Import::Beep,
        (_, "Beep") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "kernelbase.dll", "VerifyVersionInfoA") => {
            LegacyWin64Import::VerifyVersionInfoA
        }
        (_, "VerifyVersionInfoA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "kernelbase.dll", "VerSetConditionMask") => {
            LegacyWin64Import::VerSetConditionMask
        }
        (_, "VerSetConditionMask") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "kernelbase.dll", "GetVersion") => LegacyWin64Import::GetVersion,
        (_, "GetVersion") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "kernelbase.dll", "GetVersionExA") => LegacyWin64Import::GetVersionExA,
        (_, "GetVersionExA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("user32.dll", "GetSystemMetrics") => LegacyWin64Import::GetSystemMetrics,
        (_, "GetSystemMetrics") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("user32.dll", "SetWindowsHookExA") => LegacyWin64Import::SetWindowsHookExA,
        ("user32.dll", "UnhookWindowsHookEx") => LegacyWin64Import::UnhookWindowsHookEx,
        ("user32.dll", "CallNextHookEx") => LegacyWin64Import::CallNextHookEx,
        (_, "SetWindowsHookExA" | "UnhookWindowsHookEx" | "CallNextHookEx") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("user32.dll", "SetTimer") => LegacyWin64Import::SetTimer,
        ("user32.dll", "KillTimer") => LegacyWin64Import::KillTimer,
        (_, "SetTimer" | "KillTimer") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("user32.dll", "MessageBoxA") => LegacyWin64Import::MessageBox(false),
        ("user32.dll", "MessageBoxW") => LegacyWin64Import::MessageBox(true),
        (_, "MessageBoxA" | "MessageBoxW") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("advapi32.dll", "GetUserNameA") => LegacyWin64Import::GetUserNameA,
        (_, "GetUserNameA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("advapi32.dll", "GetUserNameW") => LegacyWin64Import::GetUserNameW,
        (_, "GetUserNameW") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-processthreads-l1-1-0.dll", "GetStartupInfoW") => {
            LegacyWin64Import::GetStartupInfoW
        }
        (_, "GetStartupInfoW") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-rtlsupport-l1-1-0.dll", "RtlCaptureContext") => {
            LegacyWin64Import::RtlCaptureContext
        }
        (_, "RtlCaptureContext") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-processenvironment-l1-1-0.dll", "GetStdHandle") => {
            LegacyWin64Import::GetStdHandle
        }
        (_, "GetStdHandle") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-console-l1-1-0.dll", "GetConsoleMode") => {
            LegacyWin64Import::GetConsoleMode
        }
        (_, "GetConsoleMode") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-file-l1-1-0.dll", "GetFileType") => {
            LegacyWin64Import::GetFileType
        }
        (_, "GetFileType") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "kernelbase.dll" | "api-ms-win-core-file-l1-1-0.dll", "CreateFileW") => {
            LegacyWin64Import::CreateFileW
        }
        (_, "CreateFileW") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("user32.dll", "wsprintfA") => LegacyWin64Import::WsPrintfA,
        (_, "wsprintfA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        (
            "kernel32.dll" | "kernelbase.dll" | "api-ms-win-core-file-l1-1-0.dll",
            symbol @ ("CreateFileA"
            | "ReadFile"
            | "GetFileSizeEx"
            | "GetFileInformationByHandle"
            | "SetFilePointerEx"),
        ) => match symbol {
            "CreateFileA" => LegacyWin64Import::CreateFileA,
            "ReadFile" => LegacyWin64Import::ReadFile,
            "GetFileSizeEx" => LegacyWin64Import::GetFileSizeEx,
            "GetFileInformationByHandle" => LegacyWin64Import::GetFileInformationByHandle,
            _ => LegacyWin64Import::SetFilePointerEx,
        },
        (
            _,
            "CreateFileA"
            | "ReadFile"
            | "GetFileSizeEx"
            | "GetFileInformationByHandle"
            | "SetFilePointerEx",
        ) => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }

        ("kernel32.dll", "FindFirstFileExW") => LegacyWin64Import::FindFirstFileExW,
        ("kernel32.dll", "FindFirstFileA") => LegacyWin64Import::FindFirstFileA,
        ("kernel32.dll", "FindNextFileA") => LegacyWin64Import::FindNextFileA,
        ("kernel32.dll", "FindClose") => LegacyWin64Import::FindClose,
        (_, "FindNextFileA" | "FindClose") => return Win64ImportDispatch::UnsupportedLegacyImport,
        (_, "FindFirstFileA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        (_, "FindFirstFileExW") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll", "CreateThread") => LegacyWin64Import::CreateThread,
        (_, "CreateThread") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll", "_beginthreadex") => {
            LegacyWin64Import::CrtBeginThreadEx
        }
        (_, "_beginthreadex") => return Win64ImportDispatch::UnsupportedLegacyImport,
        (
            "kernel32.dll" | "kernelbase.dll" | "api-ms-win-core-processthreads-l1-1-0.dll",
            "ExitThread",
        ) => LegacyWin64Import::ExitThread,
        (_, "ExitThread") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("ntdll.dll", "NtWriteFile") => LegacyWin64Import::NtWriteFile,
        (_, "NtWriteFile") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-synch-l1-2-0.dll", "WakeByAddressAll") => {
            LegacyWin64Import::WakeByAddressAll
        }
        (_, "WakeByAddressAll") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-synch-l1-2-0.dll", "WakeByAddressSingle") => {
            LegacyWin64Import::WakeByAddressSingle
        }
        (_, "WakeByAddressSingle") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-synch-l1-2-0.dll", "WaitOnAddress") => {
            LegacyWin64Import::WaitOnAddress
        }
        (_, "WaitOnAddress") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll", "CreateSemaphoreA") => LegacyWin64Import::CreateSemaphoreA,
        ("kernel32.dll", "ReleaseSemaphore") => LegacyWin64Import::ReleaseSemaphore,
        (_, "CreateSemaphoreA" | "ReleaseSemaphore") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("kernel32.dll", "CreateMutexA") => LegacyWin64Import::CreateMutexA,
        ("kernel32.dll", "ReleaseMutex") => LegacyWin64Import::ReleaseMutex,
        (_, "CreateMutexA" | "ReleaseMutex") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("kernel32.dll", "CreateEventA") => LegacyWin64Import::CreateEventA,
        ("kernel32.dll", "CreateEventW") => LegacyWin64Import::CreateEventW,
        ("kernel32.dll", "OpenEventA") => LegacyWin64Import::OpenEventA,
        ("kernel32.dll", "OpenEventW") => LegacyWin64Import::OpenEventW,
        ("kernel32.dll", "SetEvent") => LegacyWin64Import::SetEvent,
        ("kernel32.dll", "ResetEvent") => LegacyWin64Import::ResetEvent,
        (
            _,
            "CreateEventA" | "CreateEventW" | "OpenEventA" | "OpenEventW" | "SetEvent"
            | "ResetEvent",
        ) => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("kernel32.dll", "WaitForSingleObject") => LegacyWin64Import::WaitForSingleObject,
        ("kernel32.dll", "WaitForSingleObjectEx") => LegacyWin64Import::WaitForSingleObjectEx,
        ("kernel32.dll" | "api-ms-win-core-handle-l1-1-0.dll", "CloseHandle") => {
            LegacyWin64Import::CloseHandle
        }
        (
            "kernel32.dll" | "kernelbase.dll" | "api-ms-win-core-processthreads-l1-1-0.dll",
            "GetCurrentProcess",
        ) => LegacyWin64Import::GetCurrentProcess,
        (_, "GetCurrentProcess") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "kernelbase.dll", "GetProcessAffinityMask") => {
            LegacyWin64Import::GetProcessAffinityMask
        }
        (_, "GetProcessAffinityMask") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll", "GetCurrentThread") => LegacyWin64Import::GetCurrentThread,
        ("kernel32.dll", "SetThreadStackGuarantee") => LegacyWin64Import::SetThreadStackGuarantee,
        ("kernel32.dll" | "api-ms-win-core-processthreads-l1-1-0.dll", "SwitchToThread") => {
            LegacyWin64Import::SwitchToThread
        }
        ("kernel32.dll", "ResumeThread") => LegacyWin64Import::ResumeThread,
        (
            _,
            "WaitForSingleObject"
            | "WaitForSingleObjectEx"
            | "CloseHandle"
            | "GetCurrentThread"
            | "SetThreadStackGuarantee"
            | "SwitchToThread"
            | "ResumeThread",
        ) => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-processenvironment-l1-1-0.dll", "GetCommandLineA") => {
            LegacyWin64Import::GetCommandLineA
        }
        (_, "GetCommandLineA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-processenvironment-l1-1-0.dll", "GetCommandLineW") => {
            LegacyWin64Import::GetCommandLineW
        }
        (_, "GetCommandLineW") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-localization-l1-2-0.dll", "GetACP") => {
            LegacyWin64Import::GetACP
        }
        (_, "GetACP") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-localization-l1-2-0.dll", "GetSystemDefaultLCID") => {
            LegacyWin64Import::GetSystemDefaultLCID
        }
        (_, "GetSystemDefaultLCID") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-localization-l1-2-0.dll", "GetCPInfo") => {
            LegacyWin64Import::GetCPInfo
        }
        (_, "GetCPInfo") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-debug-l1-1-0.dll", "IsDebuggerPresent") => {
            LegacyWin64Import::IsDebuggerPresent
        }
        (_, "IsDebuggerPresent") => return Win64ImportDispatch::UnsupportedLegacyImport,
        (
            "kernel32.dll" | "api-ms-win-core-processthreads-l1-1-0.dll",
            "IsProcessorFeaturePresent",
        ) => LegacyWin64Import::IsProcessorFeaturePresent,
        (_, "IsProcessorFeaturePresent") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("kernel32.dll", "OutputDebugStringA") => LegacyWin64Import::OutputDebugStringA,
        (_, "OutputDebugStringA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-processthreads-l1-1-0.dll", "GetCurrentThreadId") => {
            LegacyWin64Import::GetCurrentThreadId
        }
        ("api-ms-win-crt-utility-l1-1-0.dll" | "ucrtbase.dll", "srand") => {
            LegacyWin64Import::CrtSrand
        }
        ("api-ms-win-crt-utility-l1-1-0.dll" | "ucrtbase.dll", "rand") => {
            LegacyWin64Import::CrtRand
        }
        (_, "srand" | "rand") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-multibyte-l1-1-0.dll" | "ucrtbase.dll", "_mbsupr_s") => {
            LegacyWin64Import::MbsuprS
        }
        (_, "_mbsupr_s") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-environment-l1-1-0.dll" | "ucrtbase.dll", "_dupenv_s") => {
            LegacyWin64Import::DupenvS
        }
        (_, "_dupenv_s") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll", "_getpid") => {
            LegacyWin64Import::GetCurrentProcessId
        }
        (_, "_getpid") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-processthreads-l1-1-0.dll", "GetCurrentProcessId") => {
            LegacyWin64Import::GetCurrentProcessId
        }
        ("kernel32.dll" | "api-ms-win-core-profile-l1-1-0.dll", "QueryPerformanceCounter") => {
            LegacyWin64Import::QueryPerformanceCounter
        }
        ("kernel32.dll", "QueryPerformanceFrequency") => {
            LegacyWin64Import::QueryPerformanceFrequency
        }
        (
            "kernel32.dll" | "api-ms-win-core-processenvironment-l1-1-0.dll",
            "GetEnvironmentVariableA",
        ) => LegacyWin64Import::GetEnvironmentVariableA,
        ("kernel32.dll", "GetEnvironmentVariableW") => LegacyWin64Import::GetEnvironmentVariableW,
        (_, "GetEnvironmentVariableW") => return Win64ImportDispatch::UnsupportedLegacyImport,
        (
            "kernel32.dll" | "api-ms-win-core-processenvironment-l1-1-0.dll",
            "GetEnvironmentStringsW",
        ) => LegacyWin64Import::GetEnvironmentStringsW,
        (_, "GetEnvironmentStringsW") => return Win64ImportDispatch::UnsupportedLegacyImport,
        (
            "kernel32.dll" | "api-ms-win-core-processenvironment-l1-1-0.dll",
            "FreeEnvironmentStringsW",
        ) => LegacyWin64Import::FreeEnvironmentStringsW,
        (_, "FreeEnvironmentStringsW") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-string-l1-1-0.dll", "WideCharToMultiByte") => {
            LegacyWin64Import::WideCharToMultiByte
        }
        (_, "WideCharToMultiByte") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-string-l1-1-0.dll", "MultiByteToWideChar") => {
            LegacyWin64Import::MultiByteToWideChar
        }
        (_, "MultiByteToWideChar") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-string-l1-1-0.dll", "GetStringTypeW") => {
            LegacyWin64Import::GetStringTypeW
        }
        (_, "GetStringTypeW") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-localization-l1-2-0.dll", "LCMapStringW") => {
            LegacyWin64Import::LCMapStringW
        }
        (_, "LCMapStringW") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-errorhandling-l1-1-0.dll", "GetLastError") => {
            LegacyWin64Import::GetLastError
        }
        ("kernel32.dll" | "api-ms-win-core-errorhandling-l1-1-0.dll", "SetLastError") => {
            LegacyWin64Import::SetLastError
        }
        ("kernel32.dll" | "api-ms-win-core-localization-l1-2-0.dll", "FormatMessageA") => {
            LegacyWin64Import::FormatMessageA
        }
        (_, "FormatMessageA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll", "SetThreadErrorMode") => LegacyWin64Import::SetThreadErrorMode,
        (_, "SetThreadErrorMode") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll", "LoadLibraryA") => LegacyWin64Import::LoadLibraryA,
        ("kernel32.dll" | "api-ms-win-core-libraryloader-l1-2-0.dll", "LoadLibraryExA") => {
            LegacyWin64Import::LoadLibraryExA
        }
        (_, "LoadLibraryExA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        (_, "LoadLibraryA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-libraryloader-l1-2-0.dll", "LoadLibraryExW") => {
            LegacyWin64Import::LoadLibraryExW
        }
        (_, "LoadLibraryExW") => return Win64ImportDispatch::UnsupportedLegacyImport,
        (
            "kernel32.dll"
            | "api-ms-win-core-libraryloader-l1-1-0.dll"
            | "api-ms-win-core-libraryloader-l1-2-0.dll",
            "FreeLibrary",
        ) => LegacyWin64Import::FreeLibrary,
        (_, "FreeLibrary") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll", "FlsAlloc") => LegacyWin64Import::FlsAlloc,
        ("kernel32.dll", "FlsGetValue") => LegacyWin64Import::FlsGetValue,
        ("kernel32.dll", "FlsSetValue") => LegacyWin64Import::FlsSetValue,
        ("kernel32.dll", "FlsFree") => LegacyWin64Import::FlsFree,
        ("kernel32.dll" | "api-ms-win-core-processthreads-l1-1-0.dll", "TlsAlloc") => {
            LegacyWin64Import::TlsAlloc
        }
        ("kernel32.dll" | "api-ms-win-core-processthreads-l1-1-0.dll", "TlsGetValue") => {
            LegacyWin64Import::TlsGetValue
        }
        ("kernel32.dll" | "api-ms-win-core-processthreads-l1-1-0.dll", "TlsSetValue") => {
            LegacyWin64Import::TlsSetValue
        }
        ("kernel32.dll" | "api-ms-win-core-processthreads-l1-1-0.dll", "TlsFree") => {
            LegacyWin64Import::TlsFree
        }
        (_, "TlsAlloc" | "TlsGetValue" | "TlsSetValue" | "TlsFree") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("kernel32.dll" | "api-ms-win-core-interlocked-l1-1-0.dll", "InitializeSListHead") => {
            LegacyWin64Import::InitializeSListHead
        }
        ("kernel32.dll", "DisableThreadLibraryCalls") => {
            LegacyWin64Import::DisableThreadLibraryCalls
        }
        ("bcryptprimitives.dll", "ProcessPrng") => LegacyWin64Import::ProcessPrng,
        (_, "ProcessPrng") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-heap-l1-1-0.dll", "GetProcessHeap") => {
            LegacyWin64Import::GetProcessHeap
        }
        ("kernel32.dll" | "api-ms-win-core-heap-l1-1-0.dll", "HeapAlloc") => {
            LegacyWin64Import::HeapAlloc
        }
        ("kernel32.dll" | "api-ms-win-core-heap-l1-1-0.dll", "HeapFree") => {
            LegacyWin64Import::HeapFree
        }
        ("kernel32.dll" | "api-ms-win-core-heap-l1-1-0.dll", "HeapReAlloc") => {
            LegacyWin64Import::HeapReAlloc
        }
        ("kernel32.dll" | "api-ms-win-core-heap-l1-1-0.dll", "HeapCreate") => {
            LegacyWin64Import::HeapCreate
        }
        ("kernel32.dll" | "api-ms-win-core-heap-l1-1-0.dll", "HeapDestroy") => {
            LegacyWin64Import::HeapDestroy
        }
        (
            _,
            "GetProcessHeap" | "HeapAlloc" | "HeapFree" | "HeapReAlloc" | "HeapCreate"
            | "HeapDestroy",
        ) => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("ucrtbase.dll" | "api-ms-win-crt-runtime-l1-1-0.dll", "_errno") => {
            LegacyWin64Import::Errno
        }
        (_, "_errno") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("ws2_32.dll" | "wsock32.dll", "gethostname" | "ORDINAL 57") => {
            LegacyWin64Import::GetHostname
        }
        (_, "gethostname" | "ORDINAL 57") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("ws2_32.dll" | "wsock32.dll", "gethostbyname" | "ORDINAL 52") => {
            LegacyWin64Import::GetHostByName
        }
        (_, "gethostbyname" | "ORDINAL 52") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("iphlpapi.dll", "GetAdaptersAddresses") => LegacyWin64Import::GetAdaptersAddresses,
        (_, "GetAdaptersAddresses") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("iphlpapi.dll", "GetAdaptersInfo") => LegacyWin64Import::GetAdaptersInfo,
        (_, "GetAdaptersInfo") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("ws2_32.dll", "getaddrinfo") => LegacyWin64Import::GetAddrInfo,
        (_, "getaddrinfo") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("ws2_32.dll", "freeaddrinfo") => LegacyWin64Import::FreeAddrInfo,
        (_, "freeaddrinfo") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("ws2_32.dll", "inet_ntop") => LegacyWin64Import::InetNtop,
        (_, "inet_ntop") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("ws2_32.dll" | "wsock32.dll", "WSAGetLastError" | "ORDINAL 111") => {
            LegacyWin64Import::GetLastError
        }
        (_, "WSAGetLastError" | "ORDINAL 111") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("ws2_32.dll" | "wsock32.dll", "WSAStartup" | "ORDINAL 115") => {
            LegacyWin64Import::WsaStartup
        }
        ("ws2_32.dll" | "wsock32.dll", "WSACleanup" | "ORDINAL 116") => {
            LegacyWin64Import::WsaCleanup
        }
        (_, "WSAStartup" | "ORDINAL 115" | "WSACleanup" | "ORDINAL 116") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("kernel32.dll", "RtlPcToFileHeader") => LegacyWin64Import::RtlPcToFileHeader,
        (_, "RtlPcToFileHeader") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-errorhandling-l1-1-0.dll", "RaiseException") => {
            LegacyWin64Import::RaiseException
        }
        (_, "RaiseException") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-synch-l1-1-0.dll", "InitializeCriticalSection") => {
            LegacyWin64Import::InitializeCriticalSection
        }
        (
            "kernel32.dll" | "api-ms-win-core-synch-l1-1-0.dll",
            "InitializeCriticalSectionAndSpinCount",
        ) => LegacyWin64Import::InitializeCriticalSectionAndSpinCount,
        ("kernel32.dll", "InitializeCriticalSectionEx") => {
            LegacyWin64Import::InitializeCriticalSectionEx
        }
        ("kernel32.dll" | "api-ms-win-core-synch-l1-1-0.dll", "EnterCriticalSection") => {
            LegacyWin64Import::EnterCriticalSection
        }
        ("kernel32.dll" | "api-ms-win-core-synch-l1-1-0.dll", "LeaveCriticalSection") => {
            LegacyWin64Import::LeaveCriticalSection
        }
        ("kernel32.dll" | "api-ms-win-core-synch-l1-1-0.dll", "DeleteCriticalSection") => {
            LegacyWin64Import::DeleteCriticalSection
        }
        ("kernel32.dll" | "api-ms-win-core-synch-l1-1-0.dll", "InitializeSRWLock") => {
            LegacyWin64Import::InitializeSrwLock
        }
        (_, "InitializeSRWLock") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-synch-l1-1-0.dll", "AcquireSRWLockExclusive") => {
            LegacyWin64Import::AcquireSrwLockExclusive
        }
        ("kernel32.dll", "TryAcquireSRWLockExclusive") => {
            LegacyWin64Import::TryAcquireSrwLockExclusive
        }
        ("kernel32.dll" | "api-ms-win-core-synch-l1-1-0.dll", "ReleaseSRWLockExclusive") => {
            LegacyWin64Import::ReleaseSrwLockExclusive
        }
        ("kernel32.dll" | "api-ms-win-core-synch-l1-1-0.dll", "InitializeConditionVariable") => {
            LegacyWin64Import::InitializeConditionVariable
        }
        ("kernel32.dll" | "api-ms-win-core-synch-l1-1-0.dll", "SleepConditionVariableSRW") => {
            LegacyWin64Import::SleepConditionVariableSrw
        }
        ("kernel32.dll" | "api-ms-win-core-synch-l1-1-0.dll", "WakeConditionVariable") => {
            LegacyWin64Import::WakeConditionVariable
        }
        ("kernel32.dll" | "api-ms-win-core-synch-l1-1-0.dll", "WakeAllConditionVariable") => {
            LegacyWin64Import::WakeAllConditionVariable
        }
        (
            _,
            "InitializeConditionVariable"
            | "SleepConditionVariableSRW"
            | "WakeConditionVariable"
            | "WakeAllConditionVariable",
        ) => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("kernel32.dll" | "kernelbase.dll", "ExpandEnvironmentStringsA") => {
            LegacyWin64Import::ExpandEnvironmentStringsA
        }
        (_, "ExpandEnvironmentStringsA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-libraryloader-l1-2-0.dll", "GetModuleHandleA") => {
            LegacyWin64Import::GetModuleHandleA
        }
        (_, "GetModuleHandleA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "api-ms-win-core-libraryloader-l1-2-0.dll", "GetModuleHandleW") => {
            LegacyWin64Import::GetModuleHandleW
        }
        ("kernel32.dll", "GetModuleHandleExA") => LegacyWin64Import::GetModuleHandleExA,
        ("kernel32.dll" | "api-ms-win-core-libraryloader-l1-2-0.dll", "GetModuleHandleExW") => {
            LegacyWin64Import::GetModuleHandleExW
        }
        ("kernel32.dll" | "api-ms-win-core-libraryloader-l1-2-0.dll", "GetModuleFileNameW") => {
            LegacyWin64Import::GetModuleFileNameW
        }
        ("kernel32.dll", "LoadLibraryW") => LegacyWin64Import::LoadLibraryW,
        ("kernel32.dll" | "api-ms-win-core-libraryloader-l1-2-0.dll", "GetProcAddress") => {
            LegacyWin64Import::GetProcAddress
        }
        (
            _,
            "InitializeCriticalSection"
            | "InitializeCriticalSectionAndSpinCount"
            | "InitializeCriticalSectionEx"
            | "EnterCriticalSection"
            | "AcquireSRWLockExclusive"
            | "TryAcquireSRWLockExclusive"
            | "ReleaseSRWLockExclusive"
            | "LeaveCriticalSection"
            | "DeleteCriticalSection",
        ) => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("api-ms-win-crt-runtime-l1-1-0.dll", symbol)
            if matches!(
                symbol,
                "_initialize_narrow_environment" | "_configure_narrow_argv" | "_cexit"
            ) =>
        {
            LegacyWin64Import::ExplicitMsvcRuntimeZero
        }
        ("api-ms-win-crt-runtime-l1-1-0.dll", "_initialize_onexit_table") => {
            LegacyWin64Import::CrtInitializeOnexitTable
        }
        ("api-ms-win-crt-runtime-l1-1-0.dll", "_register_onexit_function") => {
            LegacyWin64Import::CrtRegisterOnexitFunction
        }
        ("api-ms-win-crt-runtime-l1-1-0.dll", "_execute_onexit_table") => {
            LegacyWin64Import::CrtExecuteOnexitTable
        }
        (_, "_initialize_onexit_table" | "_register_onexit_function" | "_execute_onexit_table") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("api-ms-win-crt-runtime-l1-1-0.dll", "set_terminate") => {
            LegacyWin64Import::CrtSetTerminate
        }
        (_, "set_terminate") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-environment-l1-1-0.dll", "_putenv") => LegacyWin64Import::CrtPutenv,
        ("api-ms-win-crt-environment-l1-1-0.dll" | "ucrtbase.dll", "_putenv_s") => {
            LegacyWin64Import::CrtPutenvS
        }
        (_, "_putenv_s") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-environment-l1-1-0.dll", "getenv") => LegacyWin64Import::CrtGetenv,
        (_, "getenv") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("ucrtbase.dll" | "api-ms-win-crt-environment-l1-1-0.dll", "_wgetenv") => {
            LegacyWin64Import::CrtWgetenv
        }
        ("ucrtbase.dll" | "api-ms-win-crt-environment-l1-1-0.dll", "__p__wenviron") => {
            LegacyWin64Import::CrtWenviron
        }
        (_, "_wgetenv") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "_copysign" | "copysign") => {
            LegacyWin64Import::CopySign
        }
        (_, "_copysign" | "copysign") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "atan2f") => LegacyWin64Import::Atan2F,
        (_, "atan2f") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "cos") => LegacyWin64Import::Cos,
        (_, "cos") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "ceil") => LegacyWin64Import::Ceil,
        (_, "ceil") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "ceilf") => LegacyWin64Import::CeilF,
        (_, "ceilf") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "floor") => LegacyWin64Import::Floor,
        (_, "floor") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll", "fmodf") => LegacyWin64Import::FmodF,
        (_, "fmodf") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "_fdclass") => {
            LegacyWin64Import::FdClass
        }
        (_, "_fdclass") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "_dclass") => LegacyWin64Import::DClass,
        (_, "_dclass") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "lround") => LegacyWin64Import::LRound,
        (_, "lround") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "lroundf") => {
            LegacyWin64Import::LRoundF
        }
        (_, "lroundf") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "log") => LegacyWin64Import::Log,
        (_, "log") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "log2f") => LegacyWin64Import::Log2F,
        (_, "log2f") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "round") => LegacyWin64Import::Round,
        (_, "round") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "roundf") => LegacyWin64Import::RoundF,
        (_, "roundf") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "sin") => LegacyWin64Import::Sin,
        ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "exp") => LegacyWin64Import::Exp,
        (_, "exp") => return Win64ImportDispatch::UnsupportedLegacyImport,
        (_, "sin") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-runtime-l1-1-0.dll", "_initterm") => LegacyWin64Import::CrtInitterm,
        ("api-ms-win-crt-runtime-l1-1-0.dll", "_initterm_e") => LegacyWin64Import::CrtInittermE,
        (_, "_initterm" | "_initterm_e") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("vcomp140.dll", "_vcomp_set_num_threads") => LegacyWin64Import::VcompSetNumThreads,
        ("vcomp140.dll", "omp_set_dynamic") => LegacyWin64Import::OmpSetDynamic,
        (_, "omp_set_dynamic") => return Win64ImportDispatch::UnsupportedLegacyImport,
        (_, "_vcomp_set_num_threads") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll", "_time64") => {
            LegacyWin64Import::CrtTime64
        }
        (_, "_time64") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll", "asctime") => {
            LegacyWin64Import::CrtAsctime
        }
        (_, "asctime") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll", "_ctime64") => {
            LegacyWin64Import::CrtCtime64
        }
        (_, "_ctime64") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll", "_localtime64") => {
            LegacyWin64Import::CrtLocaltime64
        }
        (_, "_localtime64") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll", "_ftime64") => {
            LegacyWin64Import::CrtFtime64
        }
        (_, "_ftime64") => return Win64ImportDispatch::UnsupportedLegacyImport,

        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "strcmp") => {
            LegacyWin64Import::StrCmp
        }
        (_, "strcmp") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "strncmp") => {
            LegacyWin64Import::StrNCmp
        }
        (_, "strncmp") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "strlen") => {
            LegacyWin64Import::StrLen
        }
        (_, "strlen") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "strcpy") => {
            LegacyWin64Import::StrCpy
        }
        (_, "strcpy") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "strncat") => {
            LegacyWin64Import::StrNCat
        }
        (_, "strncat") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "strcat") => {
            LegacyWin64Import::StrCat
        }
        (_, "strcat") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("vcruntime140.dll" | "ucrtbase.dll" | "api-ms-win-crt-string-l1-1-0.dll", "strrchr") => {
            LegacyWin64Import::StrRChr
        }
        (_, "strrchr") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("vcruntime140.dll" | "ucrtbase.dll" | "api-ms-win-crt-string-l1-1-0.dll", "strchr") => {
            LegacyWin64Import::StrChr
        }
        (_, "strchr") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("ucrtbase.dll" | "api-ms-win-crt-convert-l1-1-0.dll", "atoi") => LegacyWin64Import::Atoi,
        ("ucrtbase.dll" | "api-ms-win-crt-convert-l1-1-0.dll", "strtol") => {
            LegacyWin64Import::Strtol
        }
        (_, "strtol") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("ucrtbase.dll" | "api-ms-win-crt-convert-l1-1-0.dll", "strtoul") => {
            LegacyWin64Import::Strtoul
        }
        (_, "strtoul") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("ucrtbase.dll" | "api-ms-win-crt-convert-l1-1-0.dll", "strtod") => {
            LegacyWin64Import::Strtod
        }
        (_, "strtod") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("ucrtbase.dll" | "api-ms-win-crt-convert-l1-1-0.dll", "strtof") => {
            LegacyWin64Import::Strtof
        }
        (_, "strtof") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("ucrtbase.dll" | "api-ms-win-crt-convert-l1-1-0.dll", "wcstombs") => {
            LegacyWin64Import::CrtWcstombs
        }
        (_, "wcstombs") => return Win64ImportDispatch::UnsupportedLegacyImport,
        (_, "atoi") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("advapi32.dll", "SetNamedSecurityInfoA") => LegacyWin64Import::SetNamedSecurityInfoA,
        (_, "SetNamedSecurityInfoA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("advapi32.dll", "AddAccessAllowedAceEx") => LegacyWin64Import::AddAccessAllowedAceEx,
        (_, "AddAccessAllowedAceEx") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-filesystem-l1-1-0.dll" | "ucrtbase.dll", "_fullpath") => {
            LegacyWin64Import::Fullpath
        }
        (_, "_fullpath") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("shell32.dll", "ShellExecuteA") => LegacyWin64Import::ShellExecuteA,
        (_, "ShellExecuteA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll", "GetFileAttributesExA") => LegacyWin64Import::GetFileAttributesExA,
        ("kernel32.dll", "GetFileAttributesExW") => LegacyWin64Import::GetFileAttributesExW,
        (_, "GetFileAttributesExA" | "GetFileAttributesExW") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("api-ms-win-crt-filesystem-l1-1-0.dll" | "ucrtbase.dll", "rename") => {
            LegacyWin64Import::Rename
        }
        (_, "rename") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-filesystem-l1-1-0.dll" | "ucrtbase.dll", "_stat64i32") => {
            LegacyWin64Import::Stat64i32
        }
        (_, "_stat64i32") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-filesystem-l1-1-0.dll" | "ucrtbase.dll", "_wstat64i32") => {
            LegacyWin64Import::Wstat64i32
        }
        (_, "_wstat64i32") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("ole32.dll" | "combase.dll", "CoInitializeEx") => LegacyWin64Import::CoInitializeEx,
        ("ole32.dll" | "combase.dll", "CoUninitialize") => LegacyWin64Import::CoUninitialize,
        ("ole32.dll" | "combase.dll", "CoInitializeSecurity") => {
            LegacyWin64Import::CoInitializeSecurity
        }
        ("ole32.dll" | "combase.dll", "CoCreateInstance") => LegacyWin64Import::CoCreateInstance,
        (_, "CoInitializeEx" | "CoUninitialize" | "CoInitializeSecurity" | "CoCreateInstance") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("kernel32.dll" | "kernelbase.dll", "GetVolumeInformationA") => {
            LegacyWin64Import::GetVolumeInformationA
        }
        (_, "GetVolumeInformationA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "kernelbase.dll", "CreateDirectoryA") => {
            LegacyWin64Import::CreateDirectoryA
        }
        (_, "CreateDirectoryA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "kernelbase.dll", "CreateDirectoryW") => {
            LegacyWin64Import::CreateDirectoryW
        }
        (_, "CreateDirectoryW") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "kernelbase.dll", "SetFileAttributesA") => {
            LegacyWin64Import::SetFileAttributesA
        }
        (_, "SetFileAttributesA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("advapi32.dll", "IsValidAcl") => LegacyWin64Import::IsValidAcl,
        (_, "IsValidAcl") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("advapi32.dll", "InitializeAcl") => LegacyWin64Import::InitializeAcl,
        (_, "InitializeAcl") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("advapi32.dll", "SetEntriesInAclA") => LegacyWin64Import::SetEntriesInAclA,
        ("kernel32.dll", "LocalFree") => LegacyWin64Import::LocalFree,
        (_, "SetEntriesInAclA" | "LocalFree") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("advapi32.dll", "AllocateAndInitializeSid") => LegacyWin64Import::AllocateAndInitializeSid,
        ("advapi32.dll", "CreateWellKnownSid") => LegacyWin64Import::CreateWellKnownSid,
        (_, "CreateWellKnownSid") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("advapi32.dll", "FreeSid") => LegacyWin64Import::FreeSid,
        (_, "AllocateAndInitializeSid" | "FreeSid") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("advapi32.dll", "RegSetValueExA") => LegacyWin64Import::RegSetValueExA,
        ("advapi32.dll", "RegQueryValueExA") => LegacyWin64Import::RegQueryValueExA,
        (_, "RegSetValueExA" | "RegQueryValueExA") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("advapi32.dll", "RegCreateKeyExA") => LegacyWin64Import::RegCreateKeyExA,
        (_, "RegCreateKeyExA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("advapi32.dll", "RegOpenKeyExA") => LegacyWin64Import::RegOpenKeyExA,
        ("advapi32.dll", "RegCloseKey") => LegacyWin64Import::RegCloseKey,
        (_, "RegOpenKeyExA" | "RegCloseKey") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("vcruntime140.dll", "strstr") => LegacyWin64Import::StrStr,
        (_, "strstr") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("vcruntime140.dll", "memchr") => LegacyWin64Import::MemChr,
        (_, "memchr") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("vcruntime140.dll", "memcmp") => LegacyWin64Import::MemCmp,
        (_, "memcmp") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "__stdio_common_vsnprintf_s") => {
            LegacyWin64Import::StdioVsnprintfS
        }
        (_, "__stdio_common_vsnprintf_s") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "__stdio_common_vsprintf_s") => {
            LegacyWin64Import::StdioVsprintfS
        }
        (_, "__stdio_common_vsprintf_s") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "__stdio_common_vsprintf") => {
            LegacyWin64Import::StdioVsprintf
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "__stdio_common_vsscanf") => {
            LegacyWin64Import::StdioVsscanf
        }
        (_, "__stdio_common_vsscanf") => return Win64ImportDispatch::UnsupportedLegacyImport,
        (_, "__stdio_common_vsprintf") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "__acrt_iob_func") => {
            LegacyWin64Import::AcRtIobFunc
        }
        (_, "__acrt_iob_func") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "_get_stream_buffer_pointers") => {
            LegacyWin64Import::StreamBufferPointers
        }
        (_, "_get_stream_buffer_pointers") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "kernelbase.dll", "EncodePointer") => LegacyWin64Import::EncodePointer,
        ("kernel32.dll" | "kernelbase.dll", "DecodePointer") => LegacyWin64Import::DecodePointer,
        (_, "EncodePointer" | "DecodePointer") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("kernel32.dll", "AreFileApisANSI") => LegacyWin64Import::AreFileApisAnsi,
        (_, "AreFileApisANSI") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "kernelbase.dll", "GlobalMemoryStatusEx") => {
            LegacyWin64Import::GlobalMemoryStatusEx
        }
        (_, "GlobalMemoryStatusEx") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("kernel32.dll" | "kernelbase.dll", "InitOnceBeginInitialize") => {
            LegacyWin64Import::InitOnceBeginInitialize
        }
        ("kernel32.dll" | "kernelbase.dll", "InitOnceComplete") => {
            LegacyWin64Import::InitOnceComplete
        }
        ("kernel32.dll" | "kernelbase.dll", "InitOnceInitialize") => {
            LegacyWin64Import::InitOnceInitialize
        }
        (_, "InitOnceBeginInitialize" | "InitOnceComplete" | "InitOnceInitialize") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("api-ms-win-crt-locale-l1-1-0.dll" | "ucrtbase.dll", "___lc_locale_name_func") => {
            LegacyWin64Import::CrtLocaleNames
        }
        (_, "___lc_locale_name_func") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-locale-l1-1-0.dll" | "ucrtbase.dll", "localeconv") => {
            LegacyWin64Import::CrtLocaleConv
        }
        (_, "localeconv") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-locale-l1-1-0.dll" | "ucrtbase.dll", "_create_locale") => {
            LegacyWin64Import::CrtCreateLocale
        }
        ("api-ms-win-crt-locale-l1-1-0.dll" | "ucrtbase.dll", "_free_locale") => {
            LegacyWin64Import::CrtFreeLocale
        }
        (_, "_create_locale" | "_free_locale") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("api-ms-win-crt-locale-l1-1-0.dll" | "ucrtbase.dll", "__pctype_func") => {
            LegacyWin64Import::CrtPctype
        }
        (_, "__pctype_func") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-locale-l1-1-0.dll" | "ucrtbase.dll", "___mb_cur_max_func") => {
            LegacyWin64Import::CrtMbCurMax
        }
        (_, "___mb_cur_max_func") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-locale-l1-1-0.dll" | "ucrtbase.dll", "___lc_codepage_func") => {
            LegacyWin64Import::CrtLocaleCodePage
        }
        (_, "___lc_codepage_func") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-locale-l1-1-0.dll" | "ucrtbase.dll", "___lc_collate_cp_func") => {
            LegacyWin64Import::CrtLocaleCollateCodePage
        }
        (_, "___lc_collate_cp_func") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-locale-l1-1-0.dll" | "ucrtbase.dll", "_wsetlocale") => {
            LegacyWin64Import::CrtSetLocale(true)
        }
        ("api-ms-win-crt-locale-l1-1-0.dll" | "ucrtbase.dll", "setlocale") => {
            LegacyWin64Import::CrtSetLocale(false)
        }
        (_, "_wsetlocale" | "setlocale") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-locale-l1-1-0.dll" | "ucrtbase.dll", "_lock_locales") => {
            LegacyWin64Import::CrtLocaleLock
        }
        ("api-ms-win-crt-locale-l1-1-0.dll" | "ucrtbase.dll", "_unlock_locales") => {
            LegacyWin64Import::CrtLocaleUnlock
        }
        (_, "_lock_locales" | "_unlock_locales") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll", "_Getdays") => {
            LegacyWin64Import::CrtTimeNames(false)
        }
        ("api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll", "_Getmonths") => {
            LegacyWin64Import::CrtTimeNames(true)
        }
        ("api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll", "_Gettnames") => {
            LegacyWin64Import::CrtTimeLocaleNames
        }
        ("api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll", "_W_Getdays") => {
            LegacyWin64Import::CrtWideTimeNames(false)
        }
        ("api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll", "_W_Getmonths") => {
            LegacyWin64Import::CrtWideTimeNames(true)
        }
        ("api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll", "_W_Gettnames") => {
            LegacyWin64Import::CrtTimeLocaleNames
        }
        (
            _,
            "_Getdays" | "_Getmonths" | "_Gettnames" | "_W_Getdays" | "_W_Getmonths"
            | "_W_Gettnames",
        ) => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "fflush") => LegacyWin64Import::Fflush,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "_fseeki64") => {
            LegacyWin64Import::Fseeki64
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "_ftelli64") => {
            LegacyWin64Import::Ftelli64
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "fsetpos") => {
            LegacyWin64Import::Fsetpos
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "fgetpos") => {
            LegacyWin64Import::Fgetpos
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "rewind") => LegacyWin64Import::Rewind,
        (_, "_fseeki64" | "_ftelli64" | "fsetpos" | "fgetpos" | "rewind") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "_open") => {
            LegacyWin64Import::CrtOpen(false)
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "_wopen") => {
            LegacyWin64Import::CrtOpen(true)
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "_read") => LegacyWin64Import::CrtRead,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "_close") => {
            LegacyWin64Import::CrtClose
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "_lseeki64") => {
            LegacyWin64Import::CrtLseek64
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "_setmode") => {
            LegacyWin64Import::CrtSetMode
        }
        (_, "_open" | "_wopen" | "_read" | "_close" | "_lseeki64" | "_setmode") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        (_, "fflush") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "fwrite") => LegacyWin64Import::Fwrite,
        (_, "fwrite") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "fread") => LegacyWin64Import::Fread,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "feof") => LegacyWin64Import::Feof,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "ferror") => LegacyWin64Import::Ferror,
        (
            "api-ms-win-crt-stdio-l1-1-0.dll"
            | "api-ms-win-crt-filesystem-l1-1-0.dll"
            | "ucrtbase.dll",
            "_lock_file",
        ) => LegacyWin64Import::LockFile,
        (
            "api-ms-win-crt-stdio-l1-1-0.dll"
            | "api-ms-win-crt-filesystem-l1-1-0.dll"
            | "ucrtbase.dll",
            "_unlock_file",
        ) => LegacyWin64Import::UnlockFile,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "fclose") => LegacyWin64Import::Fclose,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "getc" | "fgetc") => {
            LegacyWin64Import::Fgetc
        }
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "ungetc") => LegacyWin64Import::Ungetc,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "fgets") => LegacyWin64Import::Fgets,
        (
            _,
            "getc" | "fgetc" | "ungetc" | "fgets" | "fread" | "feof" | "ferror" | "fclose"
            | "_lock_file" | "_unlock_file",
        ) => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll", "strerror") => {
            LegacyWin64Import::Strerror
        }
        (_, "strerror") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "_wfopen") => {
            LegacyWin64Import::Wfopen
        }
        (_, "_wfopen") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "_wfsopen") => {
            LegacyWin64Import::Wfsopen
        }
        (_, "_wfsopen") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "fopen") => LegacyWin64Import::Fopen,
        (_, "fopen") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "_fsopen") => {
            LegacyWin64Import::Fsopen
        }
        (_, "_fsopen") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "fopen_s") => {
            LegacyWin64Import::FopenS
        }
        (_, "fopen_s") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "strcat_s") => {
            LegacyWin64Import::StrcatS
        }
        (_, "strcat_s") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "strcpy_s") => {
            LegacyWin64Import::StrcpyS
        }
        (_, "strcpy_s") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "strncpy_s") => {
            LegacyWin64Import::StrncpyS
        }
        (_, "strncpy_s") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "_strdup") => {
            LegacyWin64Import::CrtStrdup
        }
        (_, "_strdup") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "_stricmp") => {
            LegacyWin64Import::CrtStricmp
        }
        (_, "_stricmp") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "_strnicmp_l") => {
            LegacyWin64Import::CrtStrnicmpLocale
        }
        (_, "_strnicmp_l") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "tolower") => {
            LegacyWin64Import::CrtToLower
        }
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "isspace") => {
            LegacyWin64Import::CrtIsSpace
        }
        (_, "isspace") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "isalnum") => {
            LegacyWin64Import::CrtIsAlnum
        }
        (_, "isalnum") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "isalpha") => {
            LegacyWin64Import::CrtAsciiClass(CrtAsciiClass::Alpha)
        }
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "isdigit") => {
            LegacyWin64Import::CrtAsciiClass(CrtAsciiClass::Digit)
        }
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "isgraph") => {
            LegacyWin64Import::CrtAsciiClass(CrtAsciiClass::Graph)
        }
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "islower") => {
            LegacyWin64Import::CrtAsciiClass(CrtAsciiClass::Lower)
        }
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "isprint") => {
            LegacyWin64Import::CrtAsciiClass(CrtAsciiClass::Print)
        }
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "ispunct") => {
            LegacyWin64Import::CrtAsciiClass(CrtAsciiClass::Punct)
        }
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "isupper") => {
            LegacyWin64Import::CrtAsciiClass(CrtAsciiClass::Upper)
        }
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "isxdigit") => {
            LegacyWin64Import::CrtAsciiClass(CrtAsciiClass::Xdigit)
        }
        (
            _,
            "isalpha" | "isdigit" | "isgraph" | "islower" | "isprint" | "ispunct" | "isupper"
            | "isxdigit",
        ) => return Win64ImportDispatch::UnsupportedLegacyImport,

        (_, "tolower") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll", "toupper") => {
            LegacyWin64Import::CrtToUpper
        }
        (_, "toupper") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("api-ms-win-crt-heap-l1-1-0.dll" | "ucrtbase.dll", "_aligned_malloc") => {
            LegacyWin64Import::AlignedMalloc
        }
        ("api-ms-win-crt-heap-l1-1-0.dll" | "ucrtbase.dll", "_aligned_free") => {
            LegacyWin64Import::AlignedFree
        }
        (_, "_aligned_malloc" | "_aligned_free") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("msvcp140.dll", "_Mtx_init_in_situ") => LegacyWin64Import::MsvcpMutexInit,
        ("msvcp140.dll", "_Mtx_lock") => LegacyWin64Import::MsvcpMutexLock,
        ("msvcp140.dll", "_Mtx_unlock") => LegacyWin64Import::MsvcpMutexUnlock,
        ("msvcp140.dll", "_Mtx_destroy_in_situ") => LegacyWin64Import::MsvcpMutexDestroy,
        ("msvcp140.dll", "_Thrd_hardware_concurrency") => {
            LegacyWin64Import::MsvcpHardwareConcurrency
        }
        ("shell32.dll", "SHGetFolderPathA") => LegacyWin64Import::ShGetFolderPathA,
        (_, "SHGetFolderPathA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        ("shell32.dll", "SHGetSpecialFolderPathA") => LegacyWin64Import::ShGetSpecialFolderPathA,
        (_, "SHGetSpecialFolderPathA") => return Win64ImportDispatch::UnsupportedLegacyImport,
        (_, symbol)
            if matches!(
                symbol,
                "_Mtx_init_in_situ"
                    | "_Mtx_lock"
                    | "_Mtx_unlock"
                    | "_Mtx_destroy_in_situ"
                    | "_Thrd_hardware_concurrency"
            ) =>
        {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("msvcp140.dll", "?__ExceptionPtrCreate@@YAXPEAX@Z") => {
            LegacyWin64Import::MsvcpExceptionPtrCreate
        }
        ("msvcp140.dll", "?__ExceptionPtrCopy@@YAXPEAXPEBX@Z") => {
            LegacyWin64Import::MsvcpExceptionPtrCopy
        }
        ("msvcp140.dll", "?__ExceptionPtrAssign@@YAXPEAXPEBX@Z") => {
            LegacyWin64Import::MsvcpExceptionPtrAssign
        }
        ("msvcp140.dll", "?__ExceptionPtrDestroy@@YAXPEAX@Z") => {
            LegacyWin64Import::MsvcpExceptionPtrDestroy
        }
        ("msvcp140.dll", "?__ExceptionPtrCurrentException@@YAXPEAX@Z") => {
            LegacyWin64Import::MsvcpExceptionPtrCurrentException
        }
        ("msvcp140.dll", "?__ExceptionPtrRethrow@@YAXPEBX@Z") => {
            LegacyWin64Import::MsvcpExceptionPtrRethrow
        }
        (_, symbol) if symbol.contains("__ExceptionPtr") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("vcruntime140.dll", "__uncaught_exception" | "__uncaught_exceptions") => {
            LegacyWin64Import::UncaughtExceptions
        }
        (_, "__uncaught_exception" | "__uncaught_exceptions") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        ("vcruntime140.dll", "__std_exception_copy") => LegacyWin64Import::VcruntimeExceptionCopy,
        ("vcruntime140.dll", "__std_exception_destroy") => {
            LegacyWin64Import::VcruntimeExceptionDestroy
        }
        ("vcruntime140.dll" | "vcruntime140_1.dll", "__RTDynamicCast") => {
            LegacyWin64Import::RtDynamicCast
        }
        (_, "__std_exception_copy" | "__std_exception_destroy") => {
            return Win64ImportDispatch::UnsupportedLegacyImport;
        }
        (_, symbol) => match symbol {
            "malloc" => LegacyWin64Import::Malloc,
            "realloc" => LegacyWin64Import::Realloc,
            "calloc" => LegacyWin64Import::Calloc,
            "free" => LegacyWin64Import::Free,
            "_callnewh" => LegacyWin64Import::CallNewHandler,
            "strncpy" => LegacyWin64Import::Strncpy,
            "memset" => LegacyWin64Import::Memset,
            "memcpy" | "memmove" => LegacyWin64Import::MemoryCopy,
            "_CxxThrowException" => LegacyWin64Import::CxxThrowException,
            "cosf" => LegacyWin64Import::CosF,
            "expf" => LegacyWin64Import::ExpF,
            "floorf" => LegacyWin64Import::FloorF,
            "powf" => LegacyWin64Import::PowF,
            "pow" => LegacyWin64Import::Pow,
            "sinf" => LegacyWin64Import::SinF,
            "omp_get_max_threads" => LegacyWin64Import::OmpGetMaxThreads,
            "_vcomp_fork" => LegacyWin64Import::VcompFork,
            "_vcomp_for_dynamic_init" => LegacyWin64Import::VcompForDynamicInit,
            "_vcomp_for_dynamic_next" => LegacyWin64Import::VcompForDynamicNext,
            "_vcomp_for_static_simple_init" => LegacyWin64Import::VcompForStaticSimpleInit,
            "_vcomp_enter_critsect"
            | "_vcomp_leave_critsect"
            | "_vcomp_barrier"
            | "_vcomp_for_static_end" => LegacyWin64Import::VcompNoOp,
            name if name.starts_with("_vcomp_") => {
                return Win64ImportDispatch::UnsupportedVcomp;
            }
            name if msvc_udt_by_value_return_import(name) => {
                return Win64ImportDispatch::UnsupportedLegacyImport;
            }
            _ => return Win64ImportDispatch::UnsupportedLegacyImport,
        },
    };
    Win64ImportDispatch::LegacyImplemented(legacy)
}

pub(in crate::x64) fn canonical_import_trace_label(library: &str, symbol: &str) -> String {
    format!("{}!{symbol}", normalize_import_library_name(library))
}
