/* A stand-in for the native runtime, to prove the body interface (NATIVE-INTERFACE.md).
 * It implements the host table, loads modules and runs the conformance tests. It is
 * not the runtime: its variables, phrases and output are only what the tests need.
 *
 *   harness LANGUAGE MODULE OTHER_VERSION_MODULE   run the tests on one module
 *   harness --together RUST_MODULE GO_MODULE        run both in one program
 *   harness --bench LANGUAGE MODULE                 time the boundary
 *
 * Built with -DSTATIC_MODULES and linked with both modules, a MODULE is "static".
 */
#define _XOPEN_SOURCE 700
#include <dlfcn.h>
#include <math.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include "body.h"

/* ------------------------------------------------------------ values */

struct dl_object {
    atomic_int references;
    uint32_t kind;
    size_t length;           /* bytes of text; items of a list or table */
    char *data;              /* text, code, line, bytes */
    char *file;              /* line */
    size_t file_length;
    dl_value *items;         /* list; table values */
    char **keys;             /* table */
    size_t *key_lengths;
};

static atomic_long live_objects;

static int is_object(uint32_t kind) { return kind >= DL_TEXT && kind <= DL_TABLE; }

static void retain_value(dl_value v) {
    if (is_object(v.kind)) atomic_fetch_add(&v.as.object->references, 1);
}

static void release_value(dl_value v) {
    if (!is_object(v.kind)) return;
    dl_object *o = v.as.object;
    if (atomic_fetch_sub(&o->references, 1) != 1) return;
    if (o->items)
        for (size_t i = 0; i < o->length; i++) release_value(o->items[i]);
    if (o->keys)
        for (size_t i = 0; i < o->length; i++) free(o->keys[i]);
    free(o->keys); free(o->key_lengths); free(o->items); free(o->data); free(o->file); free(o);
    atomic_fetch_sub(&live_objects, 1);
}

static char *copy_bytes(const char *data, size_t length) {
    char *copy = malloc(length + 1);
    if (length) memcpy(copy, data, length);
    copy[length] = 0;
    return copy;
}

static dl_value new_object(uint32_t kind) {
    dl_object *o = calloc(1, sizeof *o);
    atomic_init(&o->references, 1);
    o->kind = kind;
    atomic_fetch_add(&live_objects, 1);
    dl_value v = {kind, 0, {0}};
    v.as.object = o;
    return v;
}

static dl_value new_text(uint32_t kind, const char *data, size_t length) {
    dl_value v = new_object(kind);
    v.as.object->data = copy_bytes(data, length);
    v.as.object->length = length;
    return v;
}

static dl_value int_value(int64_t n) { dl_value v = {DL_INT, 0, {0}}; v.as.integer = n; return v; }
static dl_value none_value(void) { dl_value v = {DL_NONE, 0, {0}}; return v; }

static int valid_utf8(const unsigned char *s, size_t n) {
    for (size_t i = 0; i < n;) {
        unsigned char c = s[i];
        size_t more; uint32_t point, least;
        if (c < 0x80) { i++; continue; }
        if ((c & 0xE0) == 0xC0) { more = 1; point = c & 0x1F; least = 0x80; }
        else if ((c & 0xF0) == 0xE0) { more = 2; point = c & 0x0F; least = 0x800; }
        else if ((c & 0xF8) == 0xF0) { more = 3; point = c & 0x07; least = 0x10000; }
        else return 0;
        if (more >= n - i) return 0;
        for (size_t k = 1; k <= more; k++) {
            if ((s[i + k] & 0xC0) != 0x80) return 0;
            point = (point << 6) | (s[i + k] & 0x3F);
        }
        if (point < least || point > 0x10FFFF || (point >= 0xD800 && point <= 0xDFFF)) return 0;
        i += more + 1;
    }
    return 1;
}

/* ------------------------------------------------------------ contexts */

typedef struct { char *name; dl_value value; } variable_entry;
typedef struct { variable_entry *entries; size_t count, room; } variables;

struct dl_context {
    dl_context *parent;      /* of a fork */
    int detached;
    atomic_int open_forks;
    variables locals;
    dl_value answer;
    char *error;             /* of the last failed operation */
    char *failure;           /* what the body said with fail() */
    dl_text language;        /* of the running body */
};

static pthread_mutex_t shared_lock = PTHREAD_MUTEX_INITIALIZER;
static variables shared;     /* in this harness: the names that start with shared_ */

static pthread_mutex_t output_lock = PTHREAD_MUTEX_INITIALIZER;
static char **said;
static size_t said_count, said_room;

static pthread_mutex_t detached_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t detached_closed = PTHREAD_COND_INITIALIZER;
static int detached_open;
static char detached_failure[256];

static atomic_bool stopping;

static dl_status refuse(dl_context *c, const char *message) {
    free(c->error);
    c->error = copy_bytes(message, strlen(message));
    return DL_ERROR;
}

static dl_status check_value(dl_context *c, dl_value v) {
    if (v.kind > DL_TABLE) return refuse(c, "a value of an unknown kind");
    if (v.kind == DL_FLOAT && !isfinite(v.as.number)) return refuse(c, "numbers must be finite");
    if (v.kind == DL_BOOL && v.as.integer != 0 && v.as.integer != 1) return refuse(c, "a boolean is 0 or 1");
    if (is_object(v.kind) && (!v.as.object || v.as.object->kind != v.kind))
        return refuse(c, "a value whose kind does not match its object");
    return DL_OK;
}

static variable_entry *find(variables *set, const char *name) {
    for (size_t i = 0; i < set->count; i++)
        if (!strcmp(set->entries[i].name, name)) return &set->entries[i];
    return NULL;
}

static void store(variables *set, const char *name, dl_value v) {
    retain_value(v);
    variable_entry *e = find(set, name);
    if (e) { release_value(e->value); e->value = v; return; }
    if (set->count == set->room) {
        set->room = set->room * 2 + 8;
        set->entries = realloc(set->entries, set->room * sizeof *set->entries);
    }
    set->entries[set->count].name = copy_bytes(name, strlen(name));
    set->entries[set->count++].value = v;
}

static void clear(variables *set) {
    for (size_t i = 0; i < set->count; i++) { free(set->entries[i].name); release_value(set->entries[i].value); }
    free(set->entries);
    memset(set, 0, sizeof *set);
}

static dl_context *new_context(const dl_context *from) {
    dl_context *c = calloc(1, sizeof *c);
    atomic_init(&c->open_forks, 0);
    c->answer = none_value();
    if (from) c->language = from->language;
    if (from)
        for (size_t i = 0; i < from->locals.count; i++)
            store(&c->locals, from->locals.entries[i].name, from->locals.entries[i].value);
    return c;
}

static void free_context(dl_context *c) {
    clear(&c->locals);
    release_value(c->answer);
    free(c->error); free(c->failure); free(c);
}

/* ------------------------------------------------------------ host operations */

static dl_status op_error(dl_context *c, dl_value *out) {
    const char *message = c->error ? c->error : "";
    *out = new_text(DL_TEXT, message, strlen(message));
    return DL_OK;
}

static void op_fail(dl_context *c, dl_text message) {
    free(c->failure);
    c->failure = copy_bytes(message.data, message.length);
}

static void op_retain(dl_context *c, dl_value v) { (void)c; retain_value(v); }
static void op_release(dl_context *c, dl_value v) { (void)c; release_value(v); }

static dl_status op_make_text(dl_context *c, dl_kind kind, dl_text t, dl_value *out) {
    if (kind != DL_TEXT && kind != DL_CODE) return refuse(c, "make_text makes text or code");
    if (!valid_utf8((const unsigned char *)t.data, t.length)) return refuse(c, "text must be UTF-8");
    *out = new_text(kind, t.data, t.length);
    return DL_OK;
}

static dl_status op_make_bytes(dl_context *c, const uint8_t *data, size_t length, dl_value *out) {
    (void)c;
    *out = new_text(DL_BYTES, (const char *)data, length);
    return DL_OK;
}

static dl_status op_make_line(dl_context *c, dl_text line, dl_text file, dl_value *out) {
    if (!valid_utf8((const unsigned char *)line.data, line.length) ||
        !valid_utf8((const unsigned char *)file.data, file.length)) return refuse(c, "text must be UTF-8");
    *out = new_text(DL_LINE, line.data, line.length);
    out->as.object->file = copy_bytes(file.data, file.length);
    out->as.object->file_length = file.length;
    return DL_OK;
}

static dl_status op_make_list(dl_context *c, const dl_value *items, size_t n, dl_value *out) {
    for (size_t i = 0; i < n; i++)
        if (check_value(c, items[i])) return DL_ERROR;
    dl_value v = new_object(DL_LIST);
    v.as.object->length = n;
    v.as.object->items = malloc((n ? n : 1) * sizeof *items);
    for (size_t i = 0; i < n; i++) { retain_value(items[i]); v.as.object->items[i] = items[i]; }
    *out = v;
    return DL_OK;
}

static dl_status op_make_table(dl_context *c, const dl_text *keys, const dl_value *values, size_t n, dl_value *out) {
    for (size_t i = 0; i < n; i++) {
        if (check_value(c, values[i])) return DL_ERROR;
        if (!valid_utf8((const unsigned char *)keys[i].data, keys[i].length)) return refuse(c, "text must be UTF-8");
        for (size_t k = 0; k < i; k++)
            if (keys[k].length == keys[i].length && !memcmp(keys[k].data, keys[i].data, keys[i].length))
                return refuse(c, "a table has each key once");
    }
    dl_value v = new_object(DL_TABLE);
    dl_object *o = v.as.object;
    o->length = n;
    o->items = malloc((n ? n : 1) * sizeof *values);
    o->keys = malloc((n ? n : 1) * sizeof *o->keys);
    o->key_lengths = malloc((n ? n : 1) * sizeof *o->key_lengths);
    for (size_t i = 0; i < n; i++) {
        retain_value(values[i]);
        o->items[i] = values[i];
        o->keys[i] = copy_bytes(keys[i].data, keys[i].length);
        o->key_lengths[i] = keys[i].length;
    }
    *out = v;
    return DL_OK;
}

static dl_status op_text(dl_context *c, dl_value v, dl_text *view) {
    if (check_value(c, v)) return DL_ERROR;
    if (v.kind != DL_TEXT && v.kind != DL_CODE && v.kind != DL_LINE) return refuse(c, "expected text");
    view->data = v.as.object->data; view->length = v.as.object->length;
    return DL_OK;
}

static dl_status op_bytes(dl_context *c, dl_value v, dl_text *view) {
    if (check_value(c, v)) return DL_ERROR;
    if (v.kind != DL_BYTES) return refuse(c, "expected bytes");
    view->data = v.as.object->data; view->length = v.as.object->length;
    return DL_OK;
}

static dl_status op_line_file(dl_context *c, dl_value v, dl_text *view) {
    if (check_value(c, v)) return DL_ERROR;
    if (v.kind != DL_LINE) return refuse(c, "expected a line");
    view->data = v.as.object->file; view->length = v.as.object->file_length;
    return DL_OK;
}

static dl_status op_length(dl_context *c, dl_value v, size_t *out) {
    if (check_value(c, v)) return DL_ERROR;
    if (v.kind != DL_LIST && v.kind != DL_TABLE) return refuse(c, "expected a list or a table");
    *out = v.as.object->length;
    return DL_OK;
}

static dl_status op_item(dl_context *c, dl_value v, size_t i, dl_value *out) {
    if (check_value(c, v)) return DL_ERROR;
    if (v.kind != DL_LIST) return refuse(c, "expected a list");
    if (i >= v.as.object->length) return refuse(c, "no such item");
    *out = v.as.object->items[i];
    retain_value(*out);
    return DL_OK;
}

static dl_status op_entry(dl_context *c, dl_value v, size_t i, dl_text *key, dl_value *out) {
    if (check_value(c, v)) return DL_ERROR;
    if (v.kind != DL_TABLE) return refuse(c, "expected a table");
    if (i >= v.as.object->length) return refuse(c, "no such entry");
    key->data = v.as.object->keys[i]; key->length = v.as.object->key_lengths[i];
    *out = v.as.object->items[i];
    retain_value(*out);
    return DL_OK;
}

static dl_status op_ints(dl_context *c, dl_value v, int64_t *into, size_t n) {
    if (check_value(c, v)) return DL_ERROR;
    if (v.kind != DL_LIST || v.as.object->length != n) return refuse(c, "expected a list of that length");
    for (size_t i = 0; i < n; i++) {
        if (v.as.object->items[i].kind != DL_INT) return refuse(c, "expected a list of integers");
        into[i] = v.as.object->items[i].as.integer;
    }
    return DL_OK;
}

static dl_status op_make_ints(dl_context *c, const int64_t *from, size_t n, dl_value *out) {
    (void)c;
    dl_value v = new_object(DL_LIST);
    v.as.object->length = n;
    v.as.object->items = malloc((n ? n : 1) * sizeof(dl_value));
    for (size_t i = 0; i < n; i++) v.as.object->items[i] = int_value(from[i]);
    *out = v;
    return DL_OK;
}

static dl_status op_fork(dl_context *c, dl_context **child) {
    *child = new_context(c);
    (*child)->parent = c;
    atomic_fetch_add(&c->open_forks, 1);
    return DL_OK;
}

static dl_status op_detach(dl_context *c, dl_context **independent) {
    *independent = new_context(c);
    (*independent)->detached = 1;
    pthread_mutex_lock(&detached_lock);
    detached_open++;
    pthread_mutex_unlock(&detached_lock);
    return DL_OK;
}

static void op_close(dl_context *c) {
    if (c->detached) {
        pthread_mutex_lock(&detached_lock);
        if (c->failure) snprintf(detached_failure, sizeof detached_failure, "%s", c->failure);
        free_context(c);
        detached_open--;
        pthread_cond_broadcast(&detached_closed);
        pthread_mutex_unlock(&detached_lock);
    } else if (c->parent) {
        dl_context *parent = c->parent;
        free_context(c);
        atomic_fetch_sub(&parent->open_forks, 1);
    } /* a call's own context is the runtime's to close */
}

static bool op_cancelled(dl_context *c) { (void)c; return atomic_load(&stopping); }

static dl_status op_resolve(dl_context *c, uint64_t from, dl_text pattern, dl_phrase *out) {
    (void)from;
    if (pattern.length == 7 && !memcmp(pattern.data, "A0 + A1", 7)) { *out = 1; return DL_OK; }
    if (pattern.length == 7 && !memcmp(pattern.data, "A0 * A1", 7)) { *out = 2; return DL_OK; }
    return refuse(c, "unknown phrase");
}

static dl_status op_call(dl_context *c, dl_phrase phrase, size_t n, const dl_value *a, dl_value *out) {
    int64_t result;
    if (n != 2 || a[0].kind != DL_INT || a[1].kind != DL_INT) return refuse(c, "expected two integers");
    int overflow = phrase == 1 ? __builtin_add_overflow(a[0].as.integer, a[1].as.integer, &result)
                 : phrase == 2 ? __builtin_mul_overflow(a[0].as.integer, a[1].as.integer, &result) : -1;
    if (overflow < 0) return refuse(c, "no such phrase");
    if (overflow) return refuse(c, "integer overflow");
    *out = int_value(result);
    return DL_OK;
}

static dl_status op_run(dl_context *c, dl_text line, dl_value *out) {
    (void)line; (void)out;
    refuse(c, "running text is not supported yet");
    return DL_UNSUPPORTED;
}

static dl_status op_answer(dl_context *c, dl_value *out) { *out = c->answer; retain_value(*out); return DL_OK; }

static dl_status op_set_answer(dl_context *c, dl_value v) {
    if (check_value(c, v)) return DL_ERROR;
    retain_value(v); release_value(c->answer); c->answer = v;
    return DL_OK;
}

static dl_status op_variable(dl_context *c, dl_text name, dl_value *out) {
    char *n = copy_bytes(name.data, name.length);
    int is_shared = !strncmp(n, "shared_", 7);
    if (is_shared) pthread_mutex_lock(&shared_lock);
    variable_entry *e = find(is_shared ? &shared : &c->locals, n);
    if (e) { *out = e->value; retain_value(*out); }
    if (is_shared) pthread_mutex_unlock(&shared_lock);
    free(n);
    return e ? DL_OK : refuse(c, "unknown variable");
}

static dl_status op_set_variable(dl_context *c, dl_text name, dl_value v) {
    if (check_value(c, v)) return DL_ERROR;
    char *n = copy_bytes(name.data, name.length);
    if (!strncmp(n, "shared_", 7)) {
        pthread_mutex_lock(&shared_lock);
        store(&shared, n, v);
        pthread_mutex_unlock(&shared_lock);
    } else store(&c->locals, n, v);
    free(n);
    return DL_OK;
}

static dl_status op_say(dl_context *c, dl_value v) {
    if (check_value(c, v)) return DL_ERROR;
    char number[32];
    const char *data = number;
    if (v.kind == DL_INT) snprintf(number, sizeof number, "%lld", (long long)v.as.integer);
    else if (v.kind == DL_TEXT) data = v.as.object->data;
    else return refuse(c, "this harness says text and integers");
    pthread_mutex_lock(&output_lock);
    if (said_count == said_room) { said_room = said_room * 2 + 64; said = realloc(said, said_room * sizeof *said); }
    said[said_count++] = copy_bytes(data, strlen(data));
    pthread_mutex_unlock(&output_lock);
    return DL_OK;
}

static dl_status op_info(dl_context *c, dl_info what, dl_value *out) {
    static const char *answers[] = {"main.def", "/program", "", "a test body"};
    if ((unsigned)what > DL_SOURCE) return refuse(c, "unknown information");
    *out = what == DL_LANGUAGE ? new_text(DL_TEXT, c->language.data, c->language.length)
                               : new_text(DL_TEXT, answers[what], strlen(answers[what]));
    return DL_OK;
}

static dl_status op_cycle(dl_context *c, dl_value *out) { (void)c; *out = none_value(); return DL_OK; }
static dl_status op_cycle_state(dl_context *c, dl_text name, dl_value *out) {
    (void)name; (void)out; return refuse(c, "there is no active hook owner");
}
static dl_status op_set_cycle_state(dl_context *c, dl_text name, dl_value v) {
    (void)name; (void)v; return refuse(c, "there is no active hook owner");
}

static const dl_host host = {
    DL_INTERFACE_VERSION, sizeof(dl_host), op_error, op_fail, op_retain, op_release,
    op_make_text, op_make_bytes, op_make_line, op_make_list, op_make_table,
    op_text, op_bytes, op_line_file, op_length, op_item, op_entry, op_ints, op_make_ints,
    op_fork, op_detach, op_close, op_cancelled, op_resolve, op_call, op_run, op_run,
    op_answer, op_set_answer, op_variable, op_set_variable, op_say, op_info,
    op_cycle, op_cycle_state, op_set_cycle_state,
};

/* ------------------------------------------------------------ modules and calls */

static char load_error[256];

#ifdef STATIC_MODULES
const dl_module *dl_module_rust(void);
const dl_module *dl_module_go(void);
#endif

static const dl_module *load(const char *language, const char *path) {
    const dl_module *(*describe)(void) = NULL;
    char symbol[64];
    snprintf(symbol, sizeof symbol, "dl_module_%s", language);
#ifdef STATIC_MODULES
    if (!strcmp(path, "static")) describe = !strcmp(language, "go") ? dl_module_go : dl_module_rust;
#endif
    if (!describe) {
        void *library = dlopen(path, RTLD_NOW | RTLD_LOCAL);
        if (!library) { snprintf(load_error, sizeof load_error, "%s", dlerror()); return NULL; }
        *(void **)&describe = dlsym(library, symbol);
        if (!describe) { snprintf(load_error, sizeof load_error, "no %s", symbol); return NULL; }
    }
    const dl_module *module = describe();
    if (module->version != DL_INTERFACE_VERSION || module->size < sizeof(dl_module)) {
        snprintf(load_error, sizeof load_error, "module is for interface %u; this runtime has %d",
                 module->version, DL_INTERFACE_VERSION);
        return NULL;
    }
    if (module->start) {
        dl_context *c = new_context(NULL);
        dl_status status = module->start(&host, c);
        if (status) snprintf(load_error, sizeof load_error, "%s", c->failure ? c->failure : "start failed");
        free_context(c);
        if (status) return NULL;
    }
    return module; /* never unloaded: threads of its bodies may still be returning */
}

/* The ids of the test bodies, as in rust/bodies.rs. */
enum { ECHO, BUILD, KEEP, DROP_KEPT, FAIL, PANIC, THREAD_PANIC, SAY_THREADS, FORKS, LEAK_FORK,
       DETACHED, DETACHED_FAILS, CANCEL, PHRASES, EMPTY, SUM_ITEMS, SUM_INTS, STATE, RUN_TEXT, BAD_VALUES };

typedef struct { dl_status status; dl_value result; char message[256]; } outcome;

static outcome invoke(const dl_module *m, dl_context *c, uint64_t id, size_t n, const dl_value *arguments) {
    outcome o = {DL_ERROR, none_value(), ""};
    for (size_t i = 0; i < m->count; i++) {
        if (m->bodies[i].definition != id) continue;
        free(c->failure); c->failure = NULL;
        c->language = m->language;
        dl_value result = none_value();
        o.status = m->bodies[i].body(&host, c, n, arguments, &result);
        if (o.status == DL_OK) {
            if (check_value(c, result)) { o.status = DL_ERROR; snprintf(o.message, sizeof o.message, "%s", c->error); }
            else o.result = result;
        } else snprintf(o.message, sizeof o.message, "%s", c->failure ? c->failure : "the body failed without a message");
        if (atomic_load(&c->open_forks)) {
            release_value(o.result); o.result = none_value();
            o.status = DL_ERROR;
            snprintf(o.message, sizeof o.message, "a forked context was not closed");
        }
        return o;
    }
    snprintf(o.message, sizeof o.message, "no body %llu", (unsigned long long)id);
    return o;
}

/* ------------------------------------------------------------ tests */

static int failures;
#define CHECK(condition) do { if (!(condition)) { \
    printf("    line %d: %s\n", __LINE__, #condition); current_failed = 1; } } while (0)
static int current_failed;
static void report(const char *name) {
    printf("%s %s\n", current_failed ? "FAIL" : "ok  ", name);
    failures += current_failed;
    current_failed = 0;
}

static dl_value text(const char *s) { return new_text(DL_TEXT, s, strlen(s)); }

static int same(dl_value a, dl_value b) {
    if (a.kind != b.kind) return 0;
    if (a.kind == DL_NONE) return 1;
    if (a.kind == DL_BOOL || a.kind == DL_INT) return a.as.integer == b.as.integer;
    if (a.kind == DL_FLOAT) return a.as.number == b.as.number;
    dl_object *x = a.as.object, *y = b.as.object;
    if (x->length != y->length) return 0;
    if (x->data && memcmp(x->data, y->data, x->length)) return 0;
    if (x->file && (x->file_length != y->file_length || memcmp(x->file, y->file, x->file_length))) return 0;
    for (size_t i = 0; x->items && i < x->length; i++) if (!same(x->items[i], y->items[i])) return 0;
    for (size_t i = 0; x->keys && i < x->length; i++) if (strcmp(x->keys[i], y->keys[i])) return 0;
    return 1;
}

/* one value of every kind, nested; the same as rust/bodies.rs builds */
static dl_value every_kind(dl_context *c) {
    dl_value items[10], inner, table;
    items[0] = none_value();
    items[1] = (dl_value){DL_BOOL, 0, {1}};
    items[2] = int_value(INT64_MIN);
    items[3] = (dl_value){DL_FLOAT, 0, {0}}; items[3].as.number = 2.5;
    items[4] = text("h\xc3\xa9llo");
    op_make_bytes(c, (const uint8_t *)"a\0b", 3, &items[5]);
    items[6] = new_text(DL_CODE, "a + 1", 5);
    op_make_line(c, (dl_text){"say 1", 5}, (dl_text){"main.def", 8}, &items[7]);
    op_make_list(c, items, 3, &inner); items[8] = inner;
    dl_text key = {"key", 3};
    op_make_table(c, &key, &items[4], 1, &table); items[9] = table;
    dl_value all;
    op_make_list(c, items, 10, &all);
    for (int i = 0; i < 10; i++) release_value(items[i]);
    return all;
}

static void *cancel_soon(void *unused) {
    (void)unused;
    struct timespec wait = {0, 30000000};
    nanosleep(&wait, NULL);
    atomic_store(&stopping, 1);
    return NULL;
}

static void wait_for_detached(void) {
    pthread_mutex_lock(&detached_lock);
    while (detached_open) pthread_cond_wait(&detached_closed, &detached_lock);
    pthread_mutex_unlock(&detached_lock);
}

static void forget_output(void) {
    for (size_t i = 0; i < said_count; i++) free(said[i]);
    said_count = 0;
}

static int has_variable(dl_context *c, const char *name) { return find(&c->locals, name) != NULL; }

typedef struct { const dl_module *module; int wrong; } hammer;
static void *call_many(void *given) {
    hammer *h = given;
    dl_context *c = new_context(NULL);
    for (int i = 0; i < 2000; i++) {
        dl_value two[2] = {int_value(i), int_value(1)};
        outcome o = invoke(h->module, c, PHRASES, 2, two);
        if (o.status != DL_OK || o.result.as.integer != (int64_t)i + 1) h->wrong++;
    }
    free_context(c);
    return NULL;
}

static int tests(const char *language, const char *path, const char *other) {
    const dl_module *m = load(language, path);
    if (!m) { printf("FAIL load: %s\n", load_error); return 1; }
    long before = atomic_load(&live_objects);
    dl_context *c = new_context(NULL);
    outcome o;

    dl_value all = every_kind(c);
    o = invoke(m, c, ECHO, 1, &all);
    CHECK(o.status == DL_OK && same(o.result, all)); release_value(o.result);
    o = invoke(m, c, BUILD, 0, NULL);
    CHECK(o.status == DL_OK && same(o.result, all)); release_value(o.result);
    release_value(all);
    CHECK(atomic_load(&live_objects) == before);
    report("echo every kind of value, nested");

    dl_value kept = text("keep me");
    o = invoke(m, c, KEEP, 1, &kept); CHECK(o.status == DL_OK);
    release_value(kept);
    CHECK(atomic_load(&live_objects) == before + 1);
    o = invoke(m, c, DROP_KEPT, 0, NULL);
    CHECK(o.status == DL_OK && o.result.kind == DL_TEXT && !strcmp(o.result.as.object->data, "keep me"));
    release_value(o.result);
    CHECK(atomic_load(&live_objects) == before);
    report("keep an argument, release it later");

    o = invoke(m, c, FAIL, 0, NULL); CHECK(o.status == DL_ERROR && !strcmp(o.message, "this body fails"));
    o = invoke(m, c, PANIC, 0, NULL); CHECK(o.status == DL_ERROR && strstr(o.message, "panicked"));
    o = invoke(m, c, THREAD_PANIC, 0, NULL); CHECK(o.status == DL_ERROR && strstr(o.message, "thread panicked"));
    o = invoke(m, c, EMPTY, 0, NULL); CHECK(o.status == DL_OK);
    CHECK(atomic_load(&live_objects) == before);
    report("fail, and panic");

    forget_output();
    dl_value counts[2] = {int_value(8), int_value(500)};
    o = invoke(m, c, SAY_THREADS, 2, counts);
    CHECK(o.status == DL_OK && said_count == 4000);
    int whole = 1;
    for (size_t i = 0; i < said_count; i++) if (strncmp(said[i], "thread ", 7)) whole = 0;
    CHECK(whole);
    forget_output();
    report("say from many threads");

    dl_value one = int_value(1);
    op_set_variable(c, (dl_text){"x", 1}, one);
    dl_value threads = int_value(8);
    o = invoke(m, c, FORKS, 1, &threads);
    CHECK(o.status == DL_OK);
    CHECK(find(&c->locals, "x")->value.as.integer == 1 && !has_variable(c, "own"));
    CHECK(find(&shared, "shared_name") != NULL);
    clear(&shared); clear(&c->locals);
    CHECK(atomic_load(&live_objects) == before);
    report("set variables in forks and shared ones");

    dl_context *abandoned = new_context(NULL); /* leaked on purpose: its fork is still open */
    o = invoke(m, abandoned, LEAK_FORK, 0, NULL);
    CHECK(o.status == DL_ERROR && strstr(o.message, "not closed"));
    report("a fork left open fails the call");

    forget_output();
    o = invoke(m, c, DETACHED, 0, NULL);
    CHECK(o.status == DL_OK);
    pthread_mutex_lock(&output_lock); size_t early = said_count; pthread_mutex_unlock(&output_lock);
    wait_for_detached();
    CHECK(early == 0 && said_count == 1 && !strcmp(said[0], "later, with x 7"));
    CHECK(!detached_failure[0]);
    o = invoke(m, c, DETACHED_FAILS, 0, NULL);
    CHECK(o.status == DL_OK);
    wait_for_detached();
    CHECK(strstr(detached_failure, "detached work failed"));
    forget_output();
    CHECK(atomic_load(&live_objects) == before);
    report("detached work that outlives its call");

    pthread_t canceller;
    pthread_create(&canceller, NULL, cancel_soon, NULL);
    o = invoke(m, c, CANCEL, 0, NULL);
    pthread_join(canceller, NULL);
    CHECK(o.status == DL_CANCELLED);
    atomic_store(&stopping, 0);
    report("cancel a long loop");

    dl_value two[2] = {int_value(2), int_value(3)};
    o = invoke(m, c, PHRASES, 2, two); CHECK(o.status == DL_OK && o.result.as.integer == 5);
    two[0] = int_value(INT64_MAX);
    o = invoke(m, c, PHRASES, 2, two); CHECK(o.status == DL_ERROR && !strcmp(o.message, "integer overflow"));
    o = invoke(m, c, RUN_TEXT, 0, NULL); CHECK(o.status == DL_UNSUPPORTED && strstr(o.message, "not supported"));
    pthread_t callers[8]; hammer hammers[8];
    for (int i = 0; i < 8; i++) { hammers[i] = (hammer){m, 0}; pthread_create(&callers[i], NULL, call_many, &hammers[i]); }
    for (int i = 0; i < 8; i++) { pthread_join(callers[i], NULL); CHECK(hammers[i].wrong == 0); }
    report("call phrases, from several threads at once");

    o = invoke(m, c, STATE, 0, NULL);
    char expected[64];
    snprintf(expected, sizeof expected, "main.def %s 42", language);
    CHECK(o.status == DL_OK && o.result.kind == DL_TEXT && !strcmp(o.result.as.object->data, expected));
    release_value(o.result);
    CHECK(c->answer.as.integer == 42);
    report("answer, variables and information");

    o = invoke(m, c, BAD_VALUES, 0, NULL);
    CHECK(o.status == DL_ERROR && !strcmp(o.message, "numbers must be finite"));
    report("values the runtime refuses");

    CHECK(load("other", other) == NULL && strstr(load_error, "interface 3"));
    report("a module of another version is refused");

    clear(&c->locals);
    free_context(c);
    c = NULL;
    CHECK(atomic_load(&live_objects) == before);
    report("no value is left over");
    if (m->stop) { dl_context *last = new_context(NULL); m->stop(&host, last); free_context(last); }
    free(said);
    printf("%d failed\n", failures);
    return failures != 0;
}

/* ------------------------------------------------------------ timing */

static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1e9 + t.tv_nsec; }

static double best(const dl_module *m, dl_context *c, uint64_t id, size_t n, const dl_value *a, int times) {
    double least = 1e30;
    for (int round = 0; round < 15; round++) {
        double start = now();
        for (int i = 0; i < times; i++) { outcome o = invoke(m, c, id, n, a); release_value(o.result); if (o.status) exit(2); }
        double each = (now() - start) / times;
        if (each < least) least = each;
    }
    return least;
}

static int bench(const char *language, const char *path) {
    const dl_module *m = load(language, path);
    if (!m) { printf("load: %s\n", load_error); return 1; }
    dl_context *c = new_context(NULL);
    c->language = m->language;
    static int64_t numbers[10000];
    for (int i = 0; i < 10000; i++) numbers[i] = i;
    dl_value list; op_make_ints(c, numbers, 10000, &list);
    dl_value two[2] = {int_value(2), int_value(3)};
    printf("empty call                      %10.1f ns\n", best(m, c, EMPTY, 0, NULL, 100000));
    printf("a call that calls one phrase    %10.1f ns\n", best(m, c, PHRASES, 2, two, 100000));
    printf("sum 10,000 integers, one by one %10.1f ns\n", best(m, c, SUM_ITEMS, 1, &list, 200));
    printf("sum 10,000 integers, in bulk    %10.1f ns\n", best(m, c, SUM_INTS, 1, &list, 200));
    release_value(list); free_context(c);
    return 0;
}

/* ------------------------------------------------------------ two languages at once */

static void interrupted(int signal_number) { (void)signal_number; atomic_store(&stopping, 1); }

typedef struct { const dl_module *module; uint64_t id; size_t count; dl_value arguments[2]; outcome result; } job;
static void *run_job(void *given) {
    job *j = given;
    dl_context *c = new_context(NULL);
    j->result = invoke(j->module, c, j->id, j->count, j->arguments);
    free_context(c);
    return NULL;
}

static void both(job jobs[2]) {
    pthread_t threads[2];
    for (int i = 0; i < 2; i++) pthread_create(&threads[i], NULL, run_job, &jobs[i]);
    for (int i = 0; i < 2; i++) pthread_join(threads[i], NULL);
}

static int together(const char *rust_path, const char *go_path) {
    /* the runtime takes the interrupt before any language runtime starts */
    struct sigaction action = {0}, now_set;
    action.sa_handler = interrupted;
    action.sa_flags = SA_ONSTACK; /* Go requires it of handlers it did not install */
    sigaction(SIGINT, &action, NULL);

    const dl_module *m[2];
    m[0] = load("rust", rust_path);
    if (!m[0]) { printf("FAIL load rust: %s\n", load_error); return 1; }
    m[1] = load("go", go_path);
    if (!m[1]) { printf("FAIL load go: %s\n", load_error); return 1; }
    long before = atomic_load(&live_objects);
    dl_context *c = new_context(NULL);
    outcome o;

    sigaction(SIGINT, NULL, &now_set);
    CHECK(now_set.sa_handler == interrupted);
    report("both load, and the runtime keeps its interrupt handler");

    for (int from = 0; from < 2; from++) {
        o = invoke(m[from], c, BUILD, 0, NULL); CHECK(o.status == DL_OK);
        dl_value made = o.result;
        o = invoke(m[!from], c, ECHO, 1, &made); CHECK(o.status == DL_OK && same(o.result, made));
        release_value(o.result); release_value(made);
    }
    report("a value made by one language is read by the other");

    pthread_t callers[8]; hammer hammers[8];
    for (int i = 0; i < 8; i++) { hammers[i] = (hammer){m[i % 2], 0}; pthread_create(&callers[i], NULL, call_many, &hammers[i]); }
    for (int i = 0; i < 8; i++) { pthread_join(callers[i], NULL); CHECK(hammers[i].wrong == 0); }
    forget_output();
    job saying[2] = {{m[0], SAY_THREADS, 2, {int_value(8), int_value(500)}, {0}},
                     {m[1], SAY_THREADS, 2, {int_value(8), int_value(500)}, {0}}};
    both(saying);
    CHECK(saying[0].result.status == DL_OK && saying[1].result.status == DL_OK && said_count == 8000);
    forget_output();
    report("threads and goroutines call the host at the same time");

    for (int round = 0; round < 20; round++) {
        job panicking[2] = {{m[0], PANIC, 0, {{0}}, {0}}, {m[1], PANIC, 0, {{0}}, {0}}};
        both(panicking);
        CHECK(panicking[0].result.status == DL_ERROR && panicking[1].result.status == DL_ERROR);
    }
    report("panics in both, a Go fault among them, stay inside");

    job looping[2] = {{m[0], CANCEL, 0, {{0}}, {0}}, {m[1], CANCEL, 0, {{0}}, {0}}};
    pthread_t threads[2];
    for (int i = 0; i < 2; i++) pthread_create(&threads[i], NULL, run_job, &looping[i]);
    struct timespec wait = {0, 30000000};
    nanosleep(&wait, NULL);
    kill(getpid(), SIGINT); /* to the process: any thread of any runtime may take it */
    for (int i = 0; i < 2; i++) pthread_join(threads[i], NULL);
    CHECK(looping[0].result.status == DL_CANCELLED && looping[1].result.status == DL_CANCELLED);
    atomic_store(&stopping, 0);
    report("an interrupt cancels the loops of both");

    forget_output();
    for (int i = 0; i < 2; i++) { o = invoke(m[i], c, DETACHED, 0, NULL); CHECK(o.status == DL_OK); }
    wait_for_detached();
    CHECK(said_count == 2);
    forget_output();
    report("detached work of both outlives its call");

    free_context(c);
    CHECK(atomic_load(&live_objects) == before);
    report("no value is left over");
    free(said);
    printf("%d failed\n", failures);
    return failures != 0;
}

int main(int argc, char **argv) {
    setvbuf(stdout, NULL, _IOLBF, 0);
    alarm(60); /* a test that hangs fails */
    if (argc == 4 && !strcmp(argv[1], "--bench")) return bench(argv[2], argv[3]);
    if (argc == 4 && !strcmp(argv[1], "--together")) return together(argv[2], argv[3]);
    if (argc == 4) return tests(argv[1], argv[2], argv[3]);
    fprintf(stderr, "usage: harness LANGUAGE MODULE OTHER | --together RUST GO | --bench LANGUAGE MODULE\n");
    return 2;
}
