#ifndef DL_BODY_H
#define DL_BODY_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define DL_INTERFACE_VERSION 2

typedef struct dl_context dl_context; /* opaque */
typedef struct dl_object dl_object;   /* opaque: counted by the runtime */
typedef uint64_t dl_phrase;           /* a definition found by dl_host.resolve */

typedef enum {
    DL_NONE, DL_BOOL, DL_INT, DL_FLOAT,
    DL_TEXT, DL_BYTES, DL_CODE, DL_LINE, DL_LIST, DL_TABLE
} dl_kind;

typedef struct {
    uint32_t kind; /* dl_kind */
    uint32_t reserved;
    union {
        int64_t integer; /* DL_INT; DL_BOOL as 0 or 1 */
        double number;   /* DL_FLOAT, always finite */
        dl_object *object;
    } as;
} dl_value;

typedef struct {
    const char *data;
    size_t length;
} dl_text;

typedef enum { DL_OK, DL_ERROR, DL_CANCELLED, DL_UNSUPPORTED } dl_status;

typedef enum { DL_FILE, DL_PROGRAM, DL_LANGUAGE, DL_SOURCE } dl_info;

typedef struct dl_host {
    uint32_t version; /* DL_INTERFACE_VERSION */
    uint32_t size;    /* sizeof(dl_host) of the runtime */

    /* errors: what the last failed operation on this context said; and a body's own */
    dl_status (*error)(dl_context *, dl_value *message);
    void (*fail)(dl_context *, dl_text message);

    /* values */
    void (*retain)(dl_context *, dl_value);
    void (*release)(dl_context *, dl_value);
    dl_status (*make_text)(dl_context *, dl_kind text_or_code, dl_text, dl_value *out);
    dl_status (*make_bytes)(dl_context *, const uint8_t *, size_t, dl_value *out);
    dl_status (*make_line)(dl_context *, dl_text line, dl_text file, dl_value *out);
    dl_status (*make_list)(dl_context *, const dl_value *items, size_t, dl_value *out);
    dl_status (*make_table)(dl_context *, const dl_text *keys, const dl_value *values,
                            size_t, dl_value *out);
    dl_status (*text)(dl_context *, dl_value, dl_text *view); /* text, code, line */
    dl_status (*bytes)(dl_context *, dl_value, dl_text *view);
    dl_status (*line_file)(dl_context *, dl_value, dl_text *view); /* empty: none */
    dl_status (*length)(dl_context *, dl_value list_or_table, size_t *out);
    dl_status (*item)(dl_context *, dl_value list, size_t, dl_value *out);
    dl_status (*entry)(dl_context *, dl_value table, size_t, dl_text *key, dl_value *out);
    dl_status (*ints)(dl_context *, dl_value list, int64_t *into, size_t);
    dl_status (*make_ints)(dl_context *, const int64_t *, size_t, dl_value *out);

    /* contexts and threads */
    dl_status (*fork)(dl_context *, dl_context **child);
    dl_status (*detach)(dl_context *, dl_context **independent);
    void (*close)(dl_context *);
    bool (*cancelled)(dl_context *);

    /* phrases */
    dl_status (*resolve)(dl_context *, uint64_t from_definition, dl_text pattern,
                         dl_phrase *out);
    dl_status (*call)(dl_context *, dl_phrase, size_t, const dl_value *, dl_value *out);
    dl_status (*run)(dl_context *, dl_text line, dl_value *out);
    dl_status (*run_lines)(dl_context *, dl_text lines, dl_value *out);

    /* state and output */
    dl_status (*answer)(dl_context *, dl_value *out);
    dl_status (*set_answer)(dl_context *, dl_value);
    dl_status (*variable)(dl_context *, dl_text name, dl_value *out);
    dl_status (*set_variable)(dl_context *, dl_text name, dl_value);
    dl_status (*say)(dl_context *, dl_value);
    dl_status (*info)(dl_context *, dl_info, dl_value *out);
    dl_status (*cycle)(dl_context *, dl_value *out); /* a table, or none */
    dl_status (*cycle_state)(dl_context *, dl_text name, dl_value *out);
    dl_status (*set_cycle_state)(dl_context *, dl_text name, dl_value);
} dl_host;

typedef dl_status (*dl_body)(const dl_host *, dl_context *,
                             size_t count, const dl_value *arguments, dl_value *result);

typedef struct {
    uint64_t definition; /* the definition's id in the IR */
    dl_body body;
} dl_body_entry;

typedef struct {
    uint32_t version; /* DL_INTERFACE_VERSION the module was built for */
    uint32_t size;    /* sizeof(dl_module) of the module */
    dl_text language;
    size_t count;
    const dl_body_entry *bodies;
    dl_status (*start)(const dl_host *, dl_context *); /* may be null */
    void (*stop)(const dl_host *, dl_context *);       /* may be null */
} dl_module;

/* Each module exports one function named for its language:
 *     const dl_module *dl_module_LANGUAGE(void);
 */

#endif
