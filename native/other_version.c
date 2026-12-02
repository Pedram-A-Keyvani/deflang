/* A module built for a version the runtime does not have: it must be refused. */
#include "body.h"

const dl_module *dl_module_other(void) {
    static const dl_module module = {DL_INTERFACE_VERSION + 1, sizeof(dl_module), {"other", 5}, 0, 0, 0, 0};
    return &module;
}
