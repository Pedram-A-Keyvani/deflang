/* The library words the translator calls. An argument is borrowed; what is returned
 * is the receiver's. */
#include "dl.h"
long word_count_of_text(dl_text a0);
long word_count_of_list(dl_list a0);
long word_count_of_other(dl_value a0, dl_where where);
/* `where` is worked out only for a value that is no text */
#define word_count_of(a0, where) ({ dl_value v_ = (a0); v_.tag == DL_TEXT ? dl_text_letters(v_.as.text) : word_count_of_other(v_, where); })
dl_list word_words_of_text(dl_text a0);
dl_list word_words_of(dl_value a0);
dl_value word_sum_of(dl_value a0, dl_where where);
dl_value word_largest_of(dl_value a0, dl_where where);
dl_value word_sum_of_list(dl_list a0, dl_where where);
dl_value word_largest_of_list(dl_list a0, dl_where where);
void word_put_table(dl_value a0, dl_table a1, dl_value a2);
dl_value word_at_table(dl_table a0, dl_value a1);
long word_has_table(dl_table a0, dl_value a1);
void word_put_named(dl_value a0, dl_table a1, dl_text a2);
dl_value word_at_named(dl_table a0, dl_text a1);
long word_has_named(dl_table a0, dl_text a1);
dl_table word_a_new_table(void);
void word_put(dl_value a0, dl_value a1, dl_value a2, dl_where where);
dl_value word_at(dl_value a0, dl_value a1, dl_where where);
long word_has(dl_value a0, dl_value a1, dl_where where);
dl_list word_names_of(dl_value a0, dl_where where);
