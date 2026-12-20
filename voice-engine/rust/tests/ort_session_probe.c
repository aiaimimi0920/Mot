// Windows x64 research helper. Use only with the verified DLL, model and
// matching C headers in a private experiment directory; never ship this tool.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>
#include <onnxruntime_c_api.h>

#if ORT_API_VERSION != 27
#error "Expected ONNX Runtime 1.27 headers"
#endif

static const OrtApi *api;

static void check(OrtStatus *status) {
    if (status) {
        fprintf(stderr, "ORT: %s\n", api->GetErrorMessage(status));
        api->ReleaseStatus(status);
        exit(1);
    }
}

static double process_ms(void) {
    FILETIME created, exited, kernel, user;
    if (!GetProcessTimes(GetCurrentProcess(), &created, &exited, &kernel, &user))
        exit(1);
    return (((UINT64)kernel.dwHighDateTime << 32) + kernel.dwLowDateTime +
            ((UINT64)user.dwHighDateTime << 32) + user.dwLowDateTime) / 10000.0;
}

int wmain(int argc, wchar_t **argv) {
    if (argc != 4) {
        fprintf(stderr, "usage: ort_session_probe DLL INPUT 1|2\n");
        return 2;
    }
    int threads;
    if (!wcscmp(argv[3], L"1")) threads = 1;
    else if (!wcscmp(argv[3], L"2")) threads = 2;
    else return 2;
    HMODULE dll = LoadLibraryExW(argv[1], NULL, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR |
                                              LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!dll) {
        fprintf(stderr, "cannot load pinned ORT: %lu\n", GetLastError());
        return 1;
    }
    typedef const OrtApiBase *(ORT_API_CALL *GetBase)(void);
    GetBase get_base = (GetBase)(void *)GetProcAddress(dll, "OrtGetApiBase");
    if (!get_base || strcmp(get_base()->GetVersionString(), "1.27.0") != 0)
        return 1;
    api = get_base()->GetApi(ORT_API_VERSION);
    if (!api) return 1;

    OrtEnv *env = NULL;
    OrtSessionOptions *options = NULL;
    OrtSession *session = NULL;
    check(api->CreateEnv(ORT_LOGGING_LEVEL_WARNING, "mot-load", &env));
    check(api->CreateSessionOptions(&options));
    check(api->SetIntraOpNumThreads(options, threads));
    check(api->SetInterOpNumThreads(options, 1));
    check(api->SetSessionGraphOptimizationLevel(options, ORT_ENABLE_ALL));

    LARGE_INTEGER freq, begin, end;
    if (!QueryPerformanceFrequency(&freq)) return 1;
    double cpu = process_ms();
    if (!QueryPerformanceCounter(&begin)) return 1;
    check(api->CreateSession(env, argv[2], options, &session));
    if (!QueryPerformanceCounter(&end)) return 1;
    cpu = process_ms() - cpu;
    OrtModelMetadata *metadata = NULL;
    OrtAllocator *allocator = NULL;
    char *type = NULL;
    check(api->GetAllocatorWithDefaultOptions(&allocator));
    check(api->SessionGetModelMetadata(session, &metadata));
    check(api->ModelMetadataLookupCustomMetadataMap(metadata, allocator, "model_type", &type));
    if (type && (strlen(type) > 64 || strspn(type, "abcdefghijklmnopqrstuvwxyz0123456789_-") != strlen(type)))
        return 1;
    printf("{\"session_ms\":%.3f,\"cpu_ms\":%.3f,\"model_type\":\"%s\"}\n",
           1000.0 * (end.QuadPart - begin.QuadPart) / freq.QuadPart, cpu, type ? type : "");
    if (type) check(api->AllocatorFree(allocator, type));
    api->ReleaseModelMetadata(metadata);

    api->ReleaseSession(session);
    api->ReleaseSessionOptions(options);
    api->ReleaseEnv(env);
    FreeLibrary(dll);
    return 0;
}
