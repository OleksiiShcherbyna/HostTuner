// LD_PRELOAD tracer for tests: appends the path of every file-system call to $TW_TRACE_FILE.
// Used only inside disposable VMs to prove that tw never touches validator key paths.
#define _GNU_SOURCE
#include <dirent.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>

static void note(const char *kind, const char *path) {
  const char *file = getenv("TW_TRACE_FILE");
  if (!file || !path) return;
  int fd = (int)syscall(SYS_openat, AT_FDCWD, file, O_WRONLY | O_APPEND | O_CREAT, 0600);
  if (fd < 0) return;
  char line[4200];
  int n = snprintf(line, sizeof line, "%s %s\n", kind, path);
  if (n > 0) (void)!write(fd, line, (size_t)n);
  syscall(SYS_close, fd);
}
#define REAL(ret, name, args) static ret (*real_##name) args; if (!real_##name) real_##name = dlsym(RTLD_NEXT, #name)

int open(const char *p, int f, ...) {
  REAL(int, open, (const char *, int, ...));
  note("open", p);
  mode_t m = 0;
  if (f & O_CREAT) { va_list a; va_start(a, f); m = va_arg(a, mode_t); va_end(a); }
  return real_open(p, f, m);
}
int open64(const char *p, int f, ...) {
  REAL(int, open64, (const char *, int, ...));
  note("open", p);
  mode_t m = 0;
  if (f & O_CREAT) { va_list a; va_start(a, f); m = va_arg(a, mode_t); va_end(a); }
  return real_open64(p, f, m);
}
int openat(int d, const char *p, int f, ...) {
  REAL(int, openat, (int, const char *, int, ...));
  note("openat", p);
  mode_t m = 0;
  if (f & O_CREAT) { va_list a; va_start(a, f); m = va_arg(a, mode_t); va_end(a); }
  return real_openat(d, p, f, m);
}
int openat64(int d, const char *p, int f, ...) {
  REAL(int, openat64, (int, const char *, int, ...));
  note("openat", p);
  mode_t m = 0;
  if (f & O_CREAT) { va_list a; va_start(a, f); m = va_arg(a, mode_t); va_end(a); }
  return real_openat64(d, p, f, m);
}
FILE *fopen(const char *p, const char *m) { REAL(FILE *, fopen, (const char *, const char *)); note("fopen", p); return real_fopen(p, m); }
FILE *fopen64(const char *p, const char *m) { REAL(FILE *, fopen64, (const char *, const char *)); note("fopen", p); return real_fopen64(p, m); }
DIR *opendir(const char *p) { REAL(DIR *, opendir, (const char *)); note("opendir", p); return real_opendir(p); }
int stat(const char *p, struct stat *b) { REAL(int, stat, (const char *, struct stat *)); note("stat", p); return real_stat(p, b); }
int lstat(const char *p, struct stat *b) { REAL(int, lstat, (const char *, struct stat *)); note("lstat", p); return real_lstat(p, b); }
int stat64(const char *p, struct stat64 *b) { REAL(int, stat64, (const char *, struct stat64 *)); note("stat", p); return real_stat64(p, b); }
int lstat64(const char *p, struct stat64 *b) { REAL(int, lstat64, (const char *, struct stat64 *)); note("lstat", p); return real_lstat64(p, b); }
int statx(int d, const char *p, int f, unsigned int mk, struct statx *b) { REAL(int, statx, (int, const char *, int, unsigned int, struct statx *)); note("statx", p); return real_statx(d, p, f, mk, b); }
ssize_t readlink(const char *p, char *buf, size_t n) { REAL(ssize_t, readlink, (const char *, char *, size_t)); note("readlink", p); return real_readlink(p, buf, n); }
int access(const char *p, int m) { REAL(int, access, (const char *, int)); note("access", p); return real_access(p, m); }
