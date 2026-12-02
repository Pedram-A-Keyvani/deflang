/* The module's description: C functions that enter the Go bodies. */
#include "body.h"
#include "_cgo_export.h"

#define BODY(id)                                                                              \
    static dl_status body_##id(const dl_host *host, dl_context *context, size_t count,        \
                               const dl_value *arguments, dl_value *result) {                 \
        return goBody(id, (dl_host *)host, context, count, (dl_value *)arguments, result);     \
    }
BODY(0) BODY(1) BODY(2) BODY(3) BODY(4) BODY(5) BODY(6) BODY(7) BODY(8) BODY(9)
BODY(10) BODY(11) BODY(12) BODY(13) BODY(14) BODY(15) BODY(16) BODY(17) BODY(18) BODY(19)

#define ENTRY(id) {id, body_##id}
static const dl_body_entry entries[] = {
    ENTRY(0), ENTRY(1), ENTRY(2), ENTRY(3), ENTRY(4), ENTRY(5), ENTRY(6), ENTRY(7), ENTRY(8), ENTRY(9),
    ENTRY(10), ENTRY(11), ENTRY(12), ENTRY(13), ENTRY(14), ENTRY(15), ENTRY(16), ENTRY(17), ENTRY(18), ENTRY(19),
};

static dl_status start(const dl_host *host, dl_context *context) { return goStart((dl_host *)host, context); }

const dl_module *dl_module_go(void) {
    static const dl_module module = {
        DL_INTERFACE_VERSION, sizeof(dl_module), {"go", 2},
        sizeof entries / sizeof *entries, entries, start, 0,
    };
    return &module;
}
