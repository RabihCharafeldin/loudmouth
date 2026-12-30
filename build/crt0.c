#pragma comment(lib, "ucrtx.lib")
/* Minimal program startup for x64 Windows against the system's own C runtime (ucrtbase).
 * Provides what the compiler and linker expect from the vendor's startup library. */
typedef unsigned long long u64;
typedef unsigned long u32;
typedef void (*pvfv)(void);
typedef int (*pifv)(void);

int _fltused = 0x9875;

#pragma section(".tls", read, write)
#pragma section(".tls$ZZZ", read, write)
#pragma section(".CRT$XLA", read)
#pragma section(".CRT$XLZ", read)
#pragma section(".CRT$XIA", read)
#pragma section(".CRT$XIZ", read)
#pragma section(".CRT$XCA", read)
#pragma section(".CRT$XCZ", read)

unsigned _tls_index = 0;
__declspec(allocate(".tls")) char _tls_start = 0;
__declspec(allocate(".tls$ZZZ")) char _tls_end = 0;
typedef void(__stdcall *tls_cb)(void *, u32, void *);
__declspec(allocate(".CRT$XLA")) const tls_cb __xl_a = 0;
__declspec(allocate(".CRT$XLZ")) const tls_cb __xl_z = 0;
__declspec(allocate(".CRT$XIA")) const pifv __xi_a[] = {0};
__declspec(allocate(".CRT$XIZ")) const pifv __xi_z[] = {0};
__declspec(allocate(".CRT$XCA")) const pvfv __xc_a[] = {0};
__declspec(allocate(".CRT$XCZ")) const pvfv __xc_z[] = {0};

typedef struct { u64 start, end, index, callbacks; u32 zero_fill, characteristics; } tls_dir;
__attribute__((used, section(".rdata$T"))) const tls_dir _tls_used = {
    (u64)&_tls_start, (u64)&_tls_end, (u64)&_tls_index, (u64)(&__xl_a + 1), 0, 0};

__declspec(dllimport) int _configure_narrow_argv(int);
__declspec(dllimport) int _initialize_narrow_environment(void);
__declspec(dllimport) char **_get_initial_narrow_environment(void);
__declspec(dllimport) char ***__p__environ(void);
__declspec(dllimport) char *getenv(const char *);
__declspec(dllimport) int _putenv(const char *);
__declspec(dllimport) int *__p___argc(void);
__declspec(dllimport) char ***__p___argv(void);
__declspec(dllimport) void _set_app_type(int);
__declspec(dllimport) int _initterm_e(const pifv *, const pifv *);
__declspec(dllimport) void _initterm(const pvfv *, const pvfv *);
__declspec(dllimport) __declspec(noreturn) void exit(int);

int main(int, char **, char **);

int start(int gui) {
  _set_app_type(gui ? 2 : 1);
  _configure_narrow_argv(1);
  _initialize_narrow_environment();
  if (_initterm_e(__xi_a, __xi_z)) return 255;
  _initterm(__xc_a, __xc_z);
  /* Blood sizes its thread pool here, before the program runs, from the number of cores, and
   * counts a thread that waits inside a Windows call as busy. Loudmouth's threads all wait
   * inside Windows calls, so on a PC with few cores some would never get to start. */
  if (!getenv("BLOOD_THREADS")) _putenv("BLOOD_THREADS=16");
  exit(main(*__p___argc(), *__p___argv(), *__p__environ()));
}
int mainCRTStartup(void) { return start(0); }
int WinMainCRTStartup(void) { return start(1); }

/* Stack probe: touch every page between rsp and rsp - rax. Preserves all registers. */
__asm__(".globl __chkstk\n.globl ___chkstk_ms\n___chkstk_ms:\n__chkstk:\n"
        "pushq %rcx\npushq %rax\ncmpq $0x1000, %rax\nleaq 24(%rsp), %rcx\njb 2f\n"
        "1: subq $0x1000, %rcx\ntestq %rcx, (%rcx)\nsubq $0x1000, %rax\ncmpq $0x1000, %rax\nja 1b\n"
        "2: subq %rax, %rcx\ntestq %rcx, (%rcx)\npopq %rax\npopq %rcx\nret\n");
