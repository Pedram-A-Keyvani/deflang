/* The C runtime of a translated def-lang program (trial). A library's C words see
 * handles only; the translated code counts references and frees.
 * DL_CHECKS=0 leaves out the position and overflow checks. */
#ifndef DL_H
#define DL_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#ifndef DL_CHECKS
#define DL_CHECKS 1
#endif

/* the tags, numbered as the compiler numbers kinds */
enum { DL_NONE, DL_BOOL, DL_INT, DL_FLOAT, DL_TEXT, DL_RANGE, DL_LIST, DL_TABLE };

typedef struct dl_buffer *dl_buffer_ref;
typedef struct { dl_buffer_ref owner; const char *at; size_t length; } dl_text; /* may point into a longer text */
typedef struct dl_list_object *dl_list;
typedef struct dl_table_object *dl_table;
typedef struct { uint8_t tag; union { long i; double f; dl_text text; dl_list list; dl_table table; } as; } dl_value;

struct dl_buffer { size_t count; char data[]; };
/* a list keeps whole numbers or texts plainly, and anything else as values */
enum { DL_EMPTY, DL_INTS, DL_TEXTS, DL_VALUES };
struct dl_list_object { size_t count, length, room; int shape; union { long *ints; dl_text *texts; dl_value *values; void *any; } items; };
struct dl_table_object { size_t count, length, room, slot_count; dl_text *keys; dl_value *values; uint32_t *slots; };

/* where an error happened: the words of a call, and the arguments they show */
typedef struct { bool is_parameter; const char *text; size_t length; int parameter; } dl_segment;
typedef struct { const dl_segment *segments; size_t count; } dl_site;
typedef struct { const dl_site *site; const dl_value *parameters; } dl_where;
extern const uint32_t dl_unprintable[][2]; /* written by the translator, from Python's tables */
extern const size_t dl_unprintable_count;

extern long dl_live; /* objects made and not yet freed */

_Noreturn void dl_said(const char *message);
_Noreturn void dl_raised(dl_where where, const char *kind, const char *message);
_Noreturn void dl_too_deep(dl_where where);
_Noreturn void dl_overflow(dl_where where);
_Noreturn void dl_out_of_range(void);
void *dl_allocate(void *old, size_t size);

/* a library word stopping the program, at the line that used it */
_Noreturn void dl_failed(dl_where where, const char *kind, const char *format, ...) __attribute__((format(printf, 3, 4)));
#define dl_fail(kind, ...) dl_failed(where, kind, __VA_ARGS__)
const char *dl_type_name(dl_value v); /* as errors name it */

static inline void dl_check(size_t position, size_t length) {
#if DL_CHECKS
    if (position >= length) dl_out_of_range();
#else
    (void)position; (void)length;
#endif
}
/* whole-number arithmetic; `where` is worked out only when it fails */
#if DL_CHECKS
#define DL_ARITHMETIC(name, builtin, a, b, where) ({ long r_; if (__builtin_expect(builtin((a), (b), &r_), 0)) dl_overflow(where); r_; })
#else
#define DL_ARITHMETIC(name, builtin, a, b, where) ((long)(a) name (long)(b))
#endif
#define DL_ADD(a, b, where) DL_ARITHMETIC(+, __builtin_add_overflow, a, b, where)
#define DL_SUB(a, b, where) DL_ARITHMETIC(-, __builtin_sub_overflow, a, b, where)
#define DL_MUL(a, b, where) DL_ARITHMETIC(*, __builtin_mul_overflow, a, b, where)

/* ---- values */
static inline dl_value dl_nothing(void) { return (dl_value){DL_NONE, {0}}; }
static inline dl_value dl_bool(long b) { return (dl_value){DL_BOOL, {.i = b}}; }
static inline dl_value dl_int(long i) { return (dl_value){DL_INT, {.i = i}}; }
static inline dl_value dl_float(double f) { return (dl_value){DL_FLOAT, {.f = f}}; }
static inline dl_value dl_of_text(dl_text t) { return (dl_value){DL_TEXT, {.text = t}}; }
static inline dl_value dl_of_list(dl_list l) { return (dl_value){DL_LIST, {.list = l}}; }
static inline dl_value dl_of_table(dl_table t) { return (dl_value){DL_TABLE, {.table = t}}; }

void dl_buffer_free(dl_buffer_ref b);
void dl_list_free(dl_list l);
void dl_table_free(dl_table t);
static inline dl_text dl_text_keep(dl_text t) { t.owner->count++; return t; }
/* a variable not yet set holds no object */
static inline void dl_text_drop(dl_text t) { if (t.owner && !--t.owner->count) dl_buffer_free(t.owner); }
static inline dl_list dl_list_keep(dl_list l) { l->count++; return l; }
static inline void dl_list_drop(dl_list l) { if (l && !--l->count) dl_list_free(l); }
static inline dl_table dl_table_keep(dl_table t) { t->count++; return t; }
static inline void dl_table_drop(dl_table t) { if (t && !--t->count) dl_table_free(t); }
static inline dl_value dl_keep(dl_value v) {
    if (v.tag == DL_TEXT) dl_text_keep(v.as.text); else if (v.tag == DL_LIST) dl_list_keep(v.as.list); else if (v.tag == DL_TABLE) dl_table_keep(v.as.table);
    return v;
}
static inline void dl_drop(dl_value v) {
    if (v.tag == DL_TEXT) dl_text_drop(v.as.text); else if (v.tag == DL_LIST) dl_list_drop(v.as.list); else if (v.tag == DL_TABLE) dl_table_drop(v.as.table);
}
/* what a word that keeps a value keeps: a list or table of its own; takes `v` over */
dl_value dl_copied(dl_value v);
static inline dl_value dl_kept(dl_value v) {
    /* one that nothing else holds, and that holds no other, is its own copy already */
    if (v.tag == DL_LIST) return v.as.list->count == 1 && v.as.list->shape != DL_VALUES ? v : dl_copied(v);
    if (v.tag == DL_TABLE) return v.as.table->count == 1 && !v.as.table->length ? v : dl_copied(v);
    return v;
}
/* a value read from a list or table must be of a kind the translator found for it */
static inline dl_value dl_expect(dl_value v, unsigned kinds) {
#if DL_CHECKS
    if (!(kinds >> v.tag & 1)) dl_said("the translator was wrong about what a list or table holds");
#else
    (void)kinds;
#endif
    return v;
}
bool dl_truth(dl_value v);

/* ---- texts */
dl_text dl_text_new(const char *data, size_t length);
bool dl_next_word(dl_text t, size_t *at, dl_text *part); /* part is borrowed from t */
long dl_text_letters(dl_text t);
dl_text dl_shown(dl_value v);   /* Python's str(v); a new reference */
dl_text dl_as_text(dl_value v); /* how `say` prints v, and a table's names are made */

/* ---- lists */
dl_list dl_list_new(void);
void dl_list_make_room(dl_list l, int shape); /* room for one more item of that shape */
static inline long dl_list_length(dl_list l) { return l->length; }
static inline void dl_list_add_int(dl_list l, long item) {
    if (__builtin_expect(l->shape != DL_INTS || l->length == l->room, 0)) dl_list_make_room(l, DL_INTS);
    if (l->shape == DL_INTS) l->items.ints[l->length++] = item; else l->items.values[l->length++] = dl_int(item);
}
static inline void dl_list_add_text(dl_list l, dl_text item) { /* the list keeps it */
    if (__builtin_expect(l->shape != DL_TEXTS || l->length == l->room, 0)) dl_list_make_room(l, DL_TEXTS);
    if (l->shape == DL_TEXTS) l->items.texts[l->length++] = dl_text_keep(item); else l->items.values[l->length++] = dl_of_text(dl_text_keep(item));
}
void dl_list_add(dl_list l, dl_value item); /* the list takes the reference over */
static inline dl_value dl_list_borrow(dl_list l, size_t n) {
    dl_check(n, l->length);
    return l->shape == DL_INTS ? dl_int(l->items.ints[n]) : l->shape == DL_TEXTS ? dl_of_text(l->items.texts[n]) : l->items.values[n];
}

/* the next item of a list gone through; it may grow meanwhile. `out` is the receiver's */
static inline bool dl_next_in(dl_list l, size_t *at, dl_value *out) {
    if (*at >= l->length) return false;
    *out = dl_keep(dl_list_borrow(l, (*at)++));
    return true;
}
/* lists that hold only whole numbers */
static inline bool dl_list_holds_ints(dl_list l) { return l->shape == DL_INTS; }
static inline void dl_check_shape(dl_list l, int shape) {
#if DL_CHECKS
    if (l->shape != shape) dl_said("the translator was wrong about what a list or table holds");
#else
    (void)l; (void)shape;
#endif
}
static inline long dl_list_int_at(dl_list l, long n) { dl_check_shape(l, DL_INTS); dl_check(n, l->length); return l->items.ints[n]; }
static inline dl_text dl_list_text_at(dl_list l, long n) { dl_check_shape(l, DL_TEXTS); dl_check(n, l->length); return l->items.texts[n]; } /* borrowed */

/* ---- tables, in the order the names were put in */
dl_table dl_table_new(void);
const dl_value *dl_table_find(dl_table t, dl_text name);
void dl_table_set(dl_table t, dl_text name, dl_value value); /* takes the value's reference over */
static inline long dl_table_length(dl_table t) { return t->length; }
static inline dl_text dl_table_name(dl_table t, long n) { dl_check(n, t->length); return t->keys[n]; } /* borrowed */

/* ---- what the translated program calls */
dl_value dl_operate(int operation, dl_value a, dl_value b, dl_where where);
dl_value dl_ask(const char *name, size_t length, dl_where where);
bool dl_next(dl_value items, size_t *cursor, size_t *size, dl_value *out, dl_where where); /* out is the receiver's */
void dl_append(dl_value list, dl_value item, dl_where where); /* takes the item over */
void dl_say(dl_value v);
void dl_result(dl_value v); /* a line of the program had a value */
int dl_run(void (*program)(void), bool recursive);
#endif
