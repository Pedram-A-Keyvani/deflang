/* Go cannot call a C function pointer: these call the host table's for it. */
#ifndef DL_GO_HELPERS_H
#define DL_GO_HELPERS_H

#include "body.h"

static inline dl_text h_text_of(const char *data, size_t length) { dl_text t = {data, length}; return t; }

static inline dl_status h_error(const dl_host *h, dl_context *c, dl_value *out) { return h->error(c, out); }
static inline void h_fail(const dl_host *h, dl_context *c, const char *s, size_t n) { h->fail(c, h_text_of(s, n)); }
static inline void h_retain(const dl_host *h, dl_context *c, dl_value v) { h->retain(c, v); }
static inline void h_release(const dl_host *h, dl_context *c, dl_value v) { h->release(c, v); }
static inline dl_status h_make_text(const dl_host *h, dl_context *c, dl_kind k, const char *s, size_t n, dl_value *out) {
    return h->make_text(c, k, h_text_of(s, n), out); }
static inline dl_status h_make_bytes(const dl_host *h, dl_context *c, const uint8_t *s, size_t n, dl_value *out) {
    return h->make_bytes(c, s, n, out); }
static inline dl_status h_make_line(const dl_host *h, dl_context *c, const char *s, size_t n,
                                    const char *f, size_t fn, dl_value *out) {
    return h->make_line(c, h_text_of(s, n), h_text_of(f, fn), out); }
static inline dl_status h_make_list(const dl_host *h, dl_context *c, const dl_value *v, size_t n, dl_value *out) {
    return h->make_list(c, v, n, out); }
static inline dl_status h_make_table(const dl_host *h, dl_context *c, const dl_text *k, const dl_value *v, size_t n, dl_value *out) {
    return h->make_table(c, k, v, n, out); }
static inline dl_status h_text(const dl_host *h, dl_context *c, dl_value v, dl_text *view) { return h->text(c, v, view); }
static inline dl_status h_length(const dl_host *h, dl_context *c, dl_value v, size_t *n) { return h->length(c, v, n); }
static inline dl_status h_item(const dl_host *h, dl_context *c, dl_value v, size_t i, dl_value *out) { return h->item(c, v, i, out); }
static inline dl_status h_ints(const dl_host *h, dl_context *c, dl_value v, int64_t *into, size_t n) { return h->ints(c, v, into, n); }
static inline dl_status h_fork(const dl_host *h, dl_context *c, dl_context **out) { return h->fork(c, out); }
static inline dl_status h_detach(const dl_host *h, dl_context *c, dl_context **out) { return h->detach(c, out); }
static inline void h_close(const dl_host *h, dl_context *c) { h->close(c); }
static inline bool h_cancelled(const dl_host *h, dl_context *c) { return h->cancelled(c); }
static inline dl_status h_resolve(const dl_host *h, dl_context *c, uint64_t from, const char *s, size_t n, dl_phrase *out) {
    return h->resolve(c, from, h_text_of(s, n), out); }
static inline dl_status h_call(const dl_host *h, dl_context *c, dl_phrase p, size_t n, const dl_value *a, dl_value *out) {
    return h->call(c, p, n, a, out); }
static inline dl_status h_run(const dl_host *h, dl_context *c, const char *s, size_t n, dl_value *out) {
    return h->run(c, h_text_of(s, n), out); }
static inline dl_status h_answer(const dl_host *h, dl_context *c, dl_value *out) { return h->answer(c, out); }
static inline dl_status h_set_answer(const dl_host *h, dl_context *c, dl_value v) { return h->set_answer(c, v); }
static inline dl_status h_variable(const dl_host *h, dl_context *c, const char *s, size_t n, dl_value *out) {
    return h->variable(c, h_text_of(s, n), out); }
static inline dl_status h_set_variable(const dl_host *h, dl_context *c, const char *s, size_t n, dl_value v) {
    return h->set_variable(c, h_text_of(s, n), v); }
static inline dl_status h_say(const dl_host *h, dl_context *c, dl_value v) { return h->say(c, v); }
static inline dl_status h_info(const dl_host *h, dl_context *c, dl_info what, dl_value *out) { return h->info(c, what, out); }

#endif
