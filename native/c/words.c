/* Library words in C, as their Python bodies have them: handles only, no memory
 * calls and no raw indexing. */
#include "words.h"
#include <stdio.h>

static const char *kind_of(dl_value v) {
    return v.tag == DL_NONE ? "NoneType" : v.tag == DL_BOOL ? "bool" : v.tag == DL_INT ? "int" : v.tag == DL_FLOAT ? "float" : v.tag == DL_TEXT ? "str" : v.tag == DL_LIST ? "list" : "dict";
}
static _Noreturn void wrong(dl_where where, const char *kind, const char *format, dl_value v) {
    char message[160]; snprintf(message, sizeof message, format, kind_of(v)); dl_raised(where, kind, message);
}
long word_count_of_text(dl_text a0) { return dl_text_letters(a0); }
long word_count_of_list(dl_list a0) { return dl_list_length(a0); }
long word_count_of_other(dl_value a0, dl_where where) {
    if (a0.tag == DL_LIST) return dl_list_length(a0.as.list);
    if (a0.tag == DL_TABLE) return a0.as.table->length;
    wrong(where, "TypeError", "object of type '%s' has no len()", a0);
}
dl_list word_words_of_text(dl_text a0) {
    dl_list words = dl_list_new();
    dl_text part;
    for (size_t at = 0; dl_next_word(a0, &at, &part);)
        dl_list_add_text(words, part);
    return words;
}
dl_list word_words_of(dl_value a0) {
    dl_text shown = dl_shown(a0);
    dl_list words = word_words_of_text(shown);
    dl_text_drop(shown);
    return words;
}
dl_value word_sum_of(dl_value a0, dl_where where) {
    dl_value total = dl_int(0), item;
    size_t cursor = 0, size = 0;
    while (dl_next(a0, &cursor, &size, &item, where)) {
        if (item.tag == DL_INT && total.tag == DL_INT) total = dl_int(DL_ADD(total.as.i, item.as.i, where));
        else dl_said("not translated yet: `sum of` over other than whole numbers");
    }
    return total;
}
dl_value word_largest_of(dl_value a0, dl_where where) {
    dl_value largest = dl_int(0), item;
    size_t cursor = 0, size = 0;
    bool any = false;
    while (dl_next(a0, &cursor, &size, &item, where)) {
        if (item.tag != DL_INT) dl_said("not translated yet: `largest of` over other than whole numbers");
        if (!any || item.as.i > largest.as.i) largest = item;
        any = true;
    }
    if (!any) dl_raised(where, "ValueError", "max() iterable argument is empty");
    return largest;
}
dl_value word_sum_of_list(dl_list a0, dl_where where) {
    if (!dl_list_holds_ints(a0)) return word_sum_of(dl_of_list(a0), where);
    long total = 0;
    for (long n = 0; n < dl_list_length(a0); n++)
        total = DL_ADD(total, dl_list_int_at(a0, n), where);
    return dl_int(total);
}
dl_value word_largest_of_list(dl_list a0, dl_where where) {
    if (!dl_list_holds_ints(a0)) return word_largest_of(dl_of_list(a0), where);
    long largest = dl_list_int_at(a0, 0);
    for (long n = 1; n < dl_list_length(a0); n++)
        if (dl_list_int_at(a0, n) > largest) largest = dl_list_int_at(a0, n);
    return dl_int(largest);
}
dl_table word_a_new_table(void) { return dl_table_new(); }
void word_put_table(dl_value a0, dl_table a1, dl_value a2) {
    dl_text name = dl_as_text(a2);
    dl_table_set(a1, name, dl_kept(dl_keep(a0)));
    dl_text_drop(name);
}
void word_put_named(dl_value a0, dl_table a1, dl_text a2) { dl_table_set(a1, a2, dl_kept(dl_keep(a0))); }
void word_put(dl_value a0, dl_value a1, dl_value a2, dl_where where) {
    if (a1.tag == DL_LIST) dl_raised(where, "TypeError", "list indices must be integers or slices, not str");
    if (a1.tag != DL_TABLE) wrong(where, "TypeError", "'%s' object does not support item assignment", a1);
    word_put_table(a0, a1.as.table, a2);
}
static const dl_value *find(dl_table table, dl_value a1) {
    dl_text name = dl_as_text(a1);
    const dl_value *found = dl_table_find(table, name);
    dl_text_drop(name);
    return found;
}
dl_value word_at_table(dl_table a0, dl_value a1) {
    const dl_value *found = find(a0, a1);
    return found ? dl_keep(*found) : dl_nothing();
}
dl_value word_at_named(dl_table a0, dl_text a1) {
    const dl_value *found = dl_table_find(a0, a1);
    return found ? dl_keep(*found) : dl_nothing();
}
dl_value word_at(dl_value a0, dl_value a1, dl_where where) {
    if (a0.tag != DL_TABLE) wrong(where, "AttributeError", "'%s' object has no attribute 'get'", a0);
    return word_at_table(a0.as.table, a1);
}
long word_has_table(dl_table a0, dl_value a1) { return find(a0, a1) != NULL; }
long word_has_named(dl_table a0, dl_text a1) { return dl_table_find(a0, a1) != NULL; }
long word_has(dl_value a0, dl_value a1, dl_where where) {
    if (a0.tag != DL_TABLE) dl_said("not translated yet: `has` of other than a table");
    (void)where;
    return word_has_table(a0.as.table, a1);
}
dl_list word_names_of(dl_value a0, dl_where where) {
    dl_list names = dl_list_new();
    dl_value item;
    size_t cursor = 0, size = 0;
    while (dl_next(a0, &cursor, &size, &item, where))
        dl_list_add(names, item);
    return names;
}
