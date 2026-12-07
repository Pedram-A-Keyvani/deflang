#define _GNU_SOURCE
#include <unistd.h>
#include "dl.h"
#include <errno.h>
#include <math.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

long dl_live;

/* ---------------------------------------------------------- errors */
static void flush(void) { if (fflush(stdout)) _exit(1); }
_Noreturn void dl_said(const char *message) { flush(); fprintf(stderr, "%s\n", message); exit(1); }
static void write_value(FILE *out, dl_value v, bool as_code);
static void write_site(FILE *out, dl_where where) {
    for (size_t i = 0; i < where.site->count; i++) {
        dl_segment s = where.site->segments[i];
        if (s.is_parameter) write_value(out, where.parameters[s.parameter], true);
        else fwrite(s.text, 1, s.length, out);
    }
}
_Noreturn void dl_raised(dl_where where, const char *kind, const char *message) {
    flush(); fputs("in '", stderr); write_site(stderr, where); fprintf(stderr, "': %s: %s\n", kind, message); exit(1);
}
_Noreturn void dl_failed(dl_where where, const char *kind, const char *format, ...) {
    char message[200];
    va_list rest; va_start(rest, format); vsnprintf(message, sizeof message, format, rest); va_end(rest);
    dl_raised(where, kind, message);
}
const char *dl_type_name(dl_value v) {
    static const char *names[] = {"NoneType", "bool", "int", "float", "str", "range", "list", "dict"};
    return names[v.tag];
}
_Noreturn void dl_too_deep(dl_where where) { flush(); fputc('\'', stderr); write_site(stderr, where); fputs("' never finishes (it keeps matching itself)\n", stderr); exit(1); }
_Noreturn void dl_overflow(dl_where where) { dl_raised(where, "OverflowError", "the result does not fit in 64 bits"); }
_Noreturn void dl_out_of_range(void) { dl_said("IndexError: list index out of range"); }

void *dl_allocate(void *old, size_t size) {
    void *p = realloc(old, size ? size : 1);
    if (!p) dl_said("MemoryError");
    return p;
}
static size_t bytes_of(size_t count, size_t each) { size_t size; if (__builtin_mul_overflow(count, each, &size)) dl_said("MemoryError"); return size; }

/* ---------------------------------------------------------- characters and texts */
static uint32_t character(const char *at, size_t left, size_t *size) {
    const unsigned char *s = (const unsigned char *)at;
    size_t n = s[0] < 0x80 ? 1 : s[0] < 0xE0 ? 2 : s[0] < 0xF0 ? 3 : 4;
    if (n > left) n = left;
    uint32_t c = n == 1 ? s[0] : s[0] & (0x7F >> n);
    for (size_t i = 1; i < n; i++) c = c << 6 | (s[i] & 0x3F);
    *size = n; return c;
}
static bool is_space(uint32_t c) {
    if (c < 0x80) return c == ' ' || (c >= 9 && c <= 13) || (c >= 28 && c <= 31);
    return c == 0x85 || c == 0xA0 || c == 0x1680 || (c >= 0x2000 && c <= 0x200A) || c == 0x2028 || c == 0x2029 || c == 0x202F || c == 0x205F || c == 0x3000;
}
static bool printable(uint32_t c) {
    size_t low = 0, high = dl_unprintable_count;
    while (low < high) { size_t mid = (low + high) / 2; if (dl_unprintable[mid][1] < c) low = mid + 1; else high = mid; }
    return low == dl_unprintable_count || c < dl_unprintable[low][0];
}
/* where `s` begins and ends without the spaces around it, looked for from both ends;
 * the text is known to be UTF-8 */
static void stripped(const char *s, size_t length, size_t *start, size_t *end) {
    size_t i = 0, size;
    while (i < length && is_space(character(s + i, length - i, &size))) i += size;
    size_t e = length;
    while (e > i) {
        size_t p = e - 1;
        while (p > i && ((unsigned char)s[p] & 0xC0) == 0x80) p--;
        if (!is_space(character(s + p, e - p, &size))) break;
        e = p;
    }
    *start = i; *end = e;
}
static dl_buffer_ref buffer_new(size_t length) {
    size_t size; if (__builtin_add_overflow(sizeof(struct dl_buffer), length, &size)) dl_said("MemoryError");
    dl_buffer_ref b = dl_allocate(NULL, size); b->count = 1; dl_live++; return b;
}
void dl_buffer_free(dl_buffer_ref b) { dl_live--; free(b); }
dl_text dl_text_new(const char *data, size_t length) {
    dl_buffer_ref b = buffer_new(length);
    if (length) memcpy(b->data, data, length);
    return (dl_text){b, b->data, length};
}
bool dl_next_word(dl_text t, size_t *at, dl_text *part) {
    size_t i = *at, size = 1;
    while (i < t.length) {
        unsigned char c = t.at[i];
        if (c < 0x80) { if (!is_space(c)) break; i++; }
        else { if (!is_space(character(t.at + i, t.length - i, &size))) break; i += size; }
    }
    size_t start = i;
    while (i < t.length) {
        unsigned char c = t.at[i];
        if (c < 0x80) { if (is_space(c)) break; i++; }
        else { if (is_space(character(t.at + i, t.length - i, &size))) break; i += size; }
    }
    *at = i;
    if (i == start) return false;
    *part = (dl_text){t.owner, t.at + start, i - start};
    return true;
}
long dl_text_letters(dl_text t) { long n = 0; for (size_t i = 0; i < t.length; i++) n += ((unsigned char)t.at[i] & 0xC0) != 0x80; return n; }

/* ---------------------------------------------------------- lists */
dl_list dl_list_new(void) { dl_list l = dl_allocate(NULL, sizeof *l); *l = (struct dl_list_object){1, 0, 0, DL_EMPTY, {0}}; dl_live++; return l; }
static size_t item_size(int shape) { return shape == DL_INTS ? sizeof(long) : shape == DL_TEXTS ? sizeof(dl_text) : sizeof(dl_value); }
void dl_list_make_room(dl_list l, int shape) {
    if (l->shape == DL_EMPTY) l->shape = shape;
    else if (l->shape != shape && l->shape != DL_VALUES) { /* from now on, values */
        size_t room = l->room ? l->room : 8;
        dl_value *values = dl_allocate(NULL, bytes_of(room, sizeof *values));
        for (size_t i = 0; i < l->length; i++) values[i] = dl_list_borrow(l, i);
        free(l->items.any); l->items.values = values; l->shape = DL_VALUES; l->room = room;
    }
    if (l->length == l->room) { l->room = l->room ? bytes_of(l->room, 2) : 8; l->items.any = dl_allocate(l->items.any, bytes_of(l->room, item_size(l->shape))); }
    else if (!l->items.any) l->items.any = dl_allocate(NULL, bytes_of(l->room, item_size(l->shape)));
}
void dl_list_add(dl_list l, dl_value item) {
    if (item.tag == DL_INT) dl_list_add_int(l, item.as.i);
    else if (item.tag == DL_TEXT) { dl_list_add_text(l, item.as.text); dl_text_drop(item.as.text); }
    else { dl_list_make_room(l, DL_VALUES); l->items.values[l->length++] = item; }
}
void dl_list_free(dl_list l) {
    if (l->shape == DL_TEXTS) for (size_t i = 0; i < l->length; i++) dl_text_drop(l->items.texts[i]);
    if (l->shape == DL_VALUES) for (size_t i = 0; i < l->length; i++) dl_drop(l->items.values[i]);
    free(l->items.any); free(l); dl_live--;
}

/* ---------------------------------------------------------- tables */
static uint64_t hash(dl_text t) { uint64_t h = 14695981039346656037u; for (size_t i = 0; i < t.length; i++) h = (h ^ (unsigned char)t.at[i]) * 1099511628211u; return h; }
dl_table dl_table_new(void) { dl_table t = dl_allocate(NULL, sizeof *t); *t = (struct dl_table_object){1, 0, 0, 0, NULL, NULL, NULL}; dl_live++; return t; }
static size_t slot(dl_table t, dl_text name) { /* where `name` is, or the empty slot it would take; a slot is a place + 1 */
    size_t i = hash(name) & (t->slot_count - 1);
    for (;;) {
        uint32_t n = t->slots[i];
        if (!n) return i;
        dl_check(n - 1, t->length);
        dl_text key = t->keys[n - 1];
        if (key.length == name.length && !memcmp(key.at, name.at, name.length)) return i;
        i = (i + 1) & (t->slot_count - 1);
    }
}
const dl_value *dl_table_find(dl_table t, dl_text name) {
    if (!t->slot_count) return NULL;
    uint32_t n = t->slots[slot(t, name)];
    return n ? &t->values[n - 1] : NULL;
}
void dl_table_set(dl_table t, dl_text name, dl_value value) {
    if (t->length + 1 >= t->slot_count / 2) {
        if (t->length >= UINT32_MAX - 1) dl_said("MemoryError");
        t->slot_count = t->slot_count ? bytes_of(t->slot_count, 2) : 16;
        free(t->slots); t->slots = dl_allocate(NULL, bytes_of(t->slot_count, sizeof *t->slots));
        memset(t->slots, 0, t->slot_count * sizeof *t->slots);
        for (size_t n = 0; n < t->length; n++) t->slots[slot(t, t->keys[n])] = n + 1;
    }
    size_t i = slot(t, name);
    uint32_t n = t->slots[i];
    if (n) { dl_value old = t->values[n - 1]; t->values[n - 1] = value; dl_drop(old); return; }
    if (t->length == t->room) {
        t->room = t->room ? bytes_of(t->room, 2) : 8;
        t->keys = dl_allocate(t->keys, bytes_of(t->room, sizeof *t->keys));
        t->values = dl_allocate(t->values, bytes_of(t->room, sizeof *t->values));
    }
    t->keys[t->length] = dl_text_keep(name); t->values[t->length] = value; t->slots[i] = ++t->length;
}
void dl_table_free(dl_table t) {
    for (size_t i = 0; i < t->length; i++) { dl_text_drop(t->keys[i]); dl_drop(t->values[i]); }
    free(t->keys); free(t->values); free(t->slots); free(t); dl_live--;
}

dl_value dl_copied(dl_value v) {
    if (v.tag == DL_LIST) {
        dl_list copy = dl_list_new();
        for (size_t i = 0; i < v.as.list->length; i++) dl_list_add(copy, dl_kept(dl_keep(dl_list_borrow(v.as.list, i))));
        dl_drop(v); return dl_of_list(copy);
    }
    if (v.tag == DL_TABLE) {
        dl_table copy = dl_table_new();
        for (size_t i = 0; i < v.as.table->length; i++) dl_table_set(copy, v.as.table->keys[i], dl_kept(dl_keep(v.as.table->values[i])));
        dl_drop(v); return dl_of_table(copy);
    }
    return v;
}
bool dl_truth(dl_value v) {
    switch (v.tag) {
    case DL_NONE: return false;
    case DL_BOOL: case DL_INT: return v.as.i != 0;
    case DL_FLOAT: return v.as.f != 0.0;
    case DL_TEXT: return v.as.text.length != 0;
    case DL_LIST: return v.as.list->length != 0;
    default: return v.as.table->length != 0;
    }
}

/* ---------------------------------------------------------- printing, as Python writes values */
static void write_float(FILE *out, double f) { /* Python's repr */
    if (isnan(f)) { fputs("nan", out); return; }
    if (isinf(f)) { fputs(f > 0 ? "inf" : "-inf", out); return; }
    char s[40];
    for (int places = 0; places <= 16; places++) { snprintf(s, sizeof s, "%.*e", places, f); if (strtod(s, NULL) == f) break; }
    char *e = strchr(s, 'e'); int exponent = atoi(e + 1); *e = 0;
    if (exponent < -4 || exponent >= 16) { fprintf(out, "%se%c%02d", s, exponent < 0 ? '-' : '+', abs(exponent)); return; }
    char digits[24]; int n = 0; const char *p = s;
    if (*p == '-') { fputc('-', out); p++; }
    for (; *p; p++) if (*p != '.') digits[n++] = *p;
    if (exponent < 0) { fputs("0.", out); for (int i = 0; i < -exponent - 1; i++) fputc('0', out); fwrite(digits, 1, n, out); return; }
    int whole = exponent + 1;
    if (n > whole) { fwrite(digits, 1, whole, out); fputc('.', out); fwrite(digits + whole, 1, n - whole, out); }
    else { fwrite(digits, 1, n, out); for (int i = n; i < whole; i++) fputc('0', out); fputs(".0", out); }
}
static void write_tidy(FILE *out, double f) { /* a whole float loses its .0 */
    if (isfinite(f) && f == trunc(f)) { if (f == 0) fputc('0', out); else fprintf(out, "%.0f", f); } else write_float(out, f);
}
static void write_repr_text(FILE *out, dl_text t) {
    char quote = memchr(t.at, '\'', t.length) && !memchr(t.at, '"', t.length) ? '"' : '\'';
    fputc(quote, out);
    for (size_t i = 0, size; i < t.length; i += size) {
        uint32_t c = character(t.at + i, t.length - i, &size);
        if (c == '\\') fputs("\\\\", out); else if (c == '\n') fputs("\\n", out); else if (c == '\r') fputs("\\r", out); else if (c == '\t') fputs("\\t", out);
        else if (c == (uint32_t)quote) fprintf(out, "\\%c", quote);
        else if (c < ' ' || c == 127) fprintf(out, "\\x%02x", c);
        else if (c > 127 && !printable(c)) fprintf(out, c < 0x100 ? "\\x%02x" : c < 0x10000 ? "\\u%04x" : "\\U%08x", c);
        else fwrite(t.at + i, 1, size, out);
    }
    fputc(quote, out);
}
static void write_repr(FILE *out, dl_value v) {
    switch (v.tag) {
    case DL_NONE: fputs("None", out); break;
    case DL_BOOL: fputs(v.as.i ? "True" : "False", out); break;
    case DL_INT: fprintf(out, "%ld", v.as.i); break;
    case DL_FLOAT: write_float(out, v.as.f); break;
    case DL_TEXT: write_repr_text(out, v.as.text); break;
    case DL_LIST:
        fputc('[', out);
        for (size_t i = 0; i < v.as.list->length; i++) { if (i) fputs(", ", out); write_repr(out, dl_list_borrow(v.as.list, i)); }
        fputc(']', out); break;
    default:
        fputc('{', out);
        for (size_t i = 0; i < v.as.table->length; i++) { if (i) fputs(", ", out); write_repr_text(out, v.as.table->keys[i]); fputs(": ", out); write_repr(out, v.as.table->values[i]); }
        fputc('}', out);
    }
}
static void write_value(FILE *out, dl_value v, bool as_code) {
    if (v.tag == DL_TEXT && as_code && !memchr(v.as.text.at, '"', v.as.text.length)) { fputc('"', out); fwrite(v.as.text.at, 1, v.as.text.length, out); fputc('"', out); }
    else if (v.tag == DL_FLOAT && as_code) write_tidy(out, v.as.f);
    else write_repr(out, v);
}
static dl_text written_text(dl_value v, bool tidy) {
    if (v.tag == DL_TEXT) return dl_text_keep(v.as.text);
    char *data = NULL; size_t length = 0;
    FILE *out = open_memstream(&data, &length); if (!out) dl_said("MemoryError");
    if (tidy && v.tag == DL_NONE) {} else if (tidy && v.tag == DL_FLOAT) write_tidy(out, v.as.f); else write_repr(out, v);
    if (fclose(out)) dl_said("MemoryError");
    dl_text t = dl_text_new(data, length); free(data); return t;
}
dl_text dl_shown(dl_value v) { return written_text(v, false); }
dl_text dl_as_text(dl_value v) { return written_text(v, true); }
static void end_line(void) { if (putchar('\n') == EOF) exit(1); }
void dl_say(dl_value v) {
    if (v.tag == DL_TEXT) fwrite(v.as.text.at, 1, v.as.text.length, stdout);
    else if (v.tag == DL_FLOAT) write_tidy(stdout, v.as.f);
    else if (v.tag != DL_NONE) write_repr(stdout, v);
    end_line();
}
void dl_result(dl_value v) {
    if (v.tag == DL_NONE) return;
    if (v.tag == DL_TEXT) fwrite(v.as.text.at, 1, v.as.text.length, stdout); else write_repr(stdout, v);
    end_line();
}

/* ---------------------------------------------------------- numbers */
static bool digit(char c) { return c >= '0' && c <= '9'; }
static bool tidy(double f, dl_value *out) { /* a whole float is a whole number; false: beyond 64 bits */
    if (isfinite(f) && f == trunc(f)) { if (!(f >= -0x1p63 && f < 0x1p63)) return false; *out = dl_int((long)f); }
    else *out = dl_float(f);
    return true;
}
/* parse_number: 0 not a number, 1 read into out, -1 does not fit (ASCII digits only) */
static int parse_number(dl_text t, dl_value *out) {
    size_t start, end;
    stripped(t.at, t.length, &start, &end);
    const char *s = t.at + start; size_t n = end - start, i = 0, digits = 0; bool real = false;
    if (i < n && (s[i] == '+' || s[i] == '-')) i++;
    while (i < n && digit(s[i])) i++, digits++;
    if (i < n && s[i] == '.') { real = true; i++; size_t after = 0; while (i < n && digit(s[i])) i++, after++; if (!digits && !after) return 0; }
    else if (!digits) return 0;
    if (i < n && (s[i] == 'e' || s[i] == 'E')) { real = true; i++; if (i < n && (s[i] == '+' || s[i] == '-')) i++; if (!(i < n && digit(s[i]))) return 0; while (i < n && digit(s[i])) i++; }
    if (i != n) return 0;
    char *copy = strndup(s, n); if (!copy) dl_said("MemoryError");
    int found = 1;
    if (real) found = tidy(strtod(copy, NULL), out) ? 1 : -1;
    else { errno = 0; long v = strtol(copy, NULL, 10); if (errno) found = -1; else *out = dl_int(v); }
    free(copy); return found;
}
static _Noreturn void expected_a_number(dl_value v) {
    flush(); fputs("expected a number, got ", stderr);
    if (v.tag == DL_NONE) fputs("nothing", stderr); else write_repr(stderr, v);
    fputc('\n', stderr); exit(1);
}
static dl_value number(dl_value v, dl_where where) {
    dl_value out;
    switch (v.tag) {
    case DL_BOOL: case DL_INT: return dl_int(v.as.i);
    case DL_FLOAT: if (!tidy(v.as.f, &out)) dl_overflow(where); return out;
    case DL_TEXT: { int found = parse_number(v.as.text, &out); if (found < 0) dl_overflow(where); if (found) return out; } /* fall through */
    default: expected_a_number(v);
    }
}
static long double real(dl_value v) { return v.tag == DL_INT ? (long double)v.as.i : (long double)v.as.f; }
static bool is_numeric(dl_value v) { dl_value ignored; return v.tag == DL_BOOL || v.tag == DL_INT || v.tag == DL_FLOAT || (v.tag == DL_TEXT && parse_number(v.as.text, &ignored)); }
/* add 0, sub 1, mul 2, < 4, > 5, <= 6, >= 7, = 8, numbers from 9; borrows a and b */
dl_value dl_operate(int operation, dl_value a, dl_value b, dl_where where) {
    if (operation == 8 && !(is_numeric(a) && is_numeric(b))) dl_said("not translated yet: `=` on values that are not numbers");
    dl_value x = number(a, where), y = number(b, where);
    if (operation >= 4 && operation <= 8) {
        long double p = real(x), q = real(y);
        return dl_bool(operation == 4 ? p < q : operation == 5 ? p > q : operation == 6 ? p <= q : operation == 7 ? p >= q : p == q);
    }
    if (x.tag == DL_INT && y.tag == DL_INT) {
        long r;
        bool over = operation == 0 ? __builtin_add_overflow(x.as.i, y.as.i, &r) : operation == 1 ? __builtin_sub_overflow(x.as.i, y.as.i, &r) : __builtin_mul_overflow(x.as.i, y.as.i, &r);
        if (over) dl_overflow(where);
        return dl_int(r);
    }
    double p = real(x), q = real(y);
    return dl_float(operation == 0 ? p + q : operation == 1 ? p - q : p * q);
}

/* ---------------------------------------------------------- input, loops */
static bool is_utf8(const unsigned char *s, size_t length) {
    for (size_t i = 0; i < length;) {
        unsigned char c = s[i]; size_t n; uint32_t v, least;
        if (c < 0x80) { i++; continue; }
        if ((c & 0xE0) == 0xC0) n = 2, v = c & 0x1F, least = 0x80;
        else if ((c & 0xF0) == 0xE0) n = 3, v = c & 0x0F, least = 0x800;
        else if ((c & 0xF8) == 0xF0) n = 4, v = c & 0x07, least = 0x10000;
        else return false;
        if (n > length - i) return false;
        for (size_t k = 1; k < n; k++) { if ((s[i + k] & 0xC0) != 0x80) return false; v = v << 6 | (s[i + k] & 0x3F); }
        if (v < least || v > 0x10FFFF || (v >= 0xD800 && v <= 0xDFFF)) return false;
        i += n;
    }
    return true;
}
dl_value dl_ask(const char *name, size_t name_length, dl_where where) {
    fputs("   ", stdout); fwrite(name, 1, name_length, stdout); fputs("? ", stdout); flush();
    char *line = NULL; size_t room = 0;
    ssize_t got = getline(&line, &room, stdin);
    if (got < 0) { if (ferror(stdin)) dl_raised(where, "OSError", strerror(errno)); dl_raised(where, "EOFError", "EOF when reading a line"); }
    size_t length = got;
    if (!is_utf8((unsigned char *)line, length)) dl_raised(where, "UnicodeDecodeError", "the input is not UTF-8");
    size_t start, end;
    stripped(line, length, &start, &end);
    dl_text text = dl_text_new(line + start, end - start);
    free(line);
    dl_value found;
    int kind = parse_number(text, &found);
    if (kind == 0) return dl_of_text(text);
    dl_text_drop(text);
    if (kind < 0) dl_overflow(where);
    return found;
}
bool dl_next(dl_value items, size_t *cursor, size_t *size, dl_value *out, dl_where where) {
    size_t at = *cursor;
    if (items.tag == DL_LIST) {
        if (at >= items.as.list->length) return false;
        *out = dl_keep(dl_list_borrow(items.as.list, at)); *cursor = at + 1; return true;
    }
    if (items.tag == DL_TEXT) {
        if (at >= items.as.text.length) return false;
        size_t n; character(items.as.text.at + at, items.as.text.length - at, &n);
        *out = dl_of_text(dl_text_new(items.as.text.at + at, n)); *cursor = at + n; return true;
    }
    if (items.tag == DL_TABLE) {
        if (!at) *size = items.as.table->length;
        else if (items.as.table->length != *size) dl_raised(where, "RuntimeError", "dictionary changed size during iteration");
        if (at >= items.as.table->length) return false;
        *out = dl_of_text(dl_text_keep(items.as.table->keys[at])); *cursor = at + 1; return true;
    }
    char message[80]; snprintf(message, sizeof message, "'%s' object is not iterable", items.tag == DL_NONE ? "NoneType" : items.tag == DL_BOOL ? "bool" : items.tag == DL_INT ? "int" : "float");
    dl_raised(where, "TypeError", message);
}
void dl_append(dl_value list, dl_value item, dl_where where) {
    if (list.tag != DL_LIST) {
        static const char *kinds[] = {"NoneType", "bool", "int", "float", "str", "range", "list", "dict"};
        char message[80]; snprintf(message, sizeof message, "'%s' object has no attribute 'append'", kinds[list.tag]);
        dl_raised(where, "AttributeError", message);
    }
    dl_list_add(list.as.list, item);
}

/* ---------------------------------------------------------- the program */
static void *thread(void *program) { ((void (*)(void))program)(); return NULL; }
int dl_run(void (*program)(void), bool recursive) {
    if (recursive) { /* room for the deepest calls allowed, whatever a def keeps */
        pthread_attr_t attributes; pthread_t t;
        if (pthread_attr_init(&attributes) || pthread_attr_setstacksize(&attributes, (size_t)1 << 28) || pthread_create(&t, &attributes, thread, (void *)program) || pthread_join(t, NULL)) dl_said("the program could not start");
    } else program();
    flush();
    if (getenv("DEFLANG_COUNT_OBJECTS")) fprintf(stderr, "objects left: %ld\n", dl_live);
    return 0;
}
