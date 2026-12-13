// Guest-only fault injection. Fail the first scheduler change after swappiness.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

ssize_t write(int fd, const void *data, size_t len) {
    static ssize_t (*real_write)(int, const void *, size_t);
    static int failed;
    if (!real_write) real_write = dlsym(RTLD_NEXT, "write");
    char link[64], path[4096];
    snprintf(link, sizeof(link), "/proc/self/fd/%d", fd);
    ssize_t n = readlink(link, path, sizeof(path)-1);
    if (!failed && n > 0 && len == strlen("mq-deadline") && !memcmp(data, "mq-deadline", len)) {
        path[n] = 0;
        if (strstr(path, "/queue/scheduler")) {
            failed = 1;
            errno = EIO;
            return -1;
        }
    }
    return real_write(fd, data, len);
}
