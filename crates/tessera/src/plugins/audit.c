#include <os/log.h>
#include <pthread.h>
#include <stddef.h>
#include <stdint.h>
#include <unistd.h>

static pthread_once_t setup = PTHREAD_ONCE_INIT;
static os_log_t permission_log;

static void setup_permission_log(void) {
    permission_log = os_log_create("com.mneves.tessera", "plugin-permissions");
}

void tessera_audit_permission(const char *plugin, uint64_t run,
                              const char *action, size_t count) {
    pthread_once(&setup, setup_permission_log);
    os_log(permission_log,
           "uid=%{public}u plugin=%{public}s run=%{public}llu action=%{public}s count=%{public}zu",
           (unsigned)getuid(), plugin, (unsigned long long)run, action, count);
}
