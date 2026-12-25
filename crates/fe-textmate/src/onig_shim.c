/* Optional native regex adapter. Rust owns grammar loading, association,
 * tokenization, scope state, limits and document ranges. This narrow adapter
 * uses only public Oniguruma APIs; there is no language-runtime execution.
 */
#include <oniguruma.h>
#include <stdint.h>
#include <stddef.h>
#include <limits.h>

enum { FE_MAX_CAPTURE_GROUPS = 1024, FE_INVALID = -20001 };

int fe_onig_initialize(void) {
    OnigEncoding encoding = ONIG_ENCODING_UTF8;
    return onig_initialize(&encoding, 1);
}

void *fe_onig_compile(const unsigned char *pattern, size_t length, int *error) {
    if (length > 32768 || !pattern || !error) {
        if (error) *error = FE_INVALID;
        return NULL;
    }
    OnigRegex regex = NULL;
    OnigErrorInfo info;
    *error = onig_new(&regex, pattern, pattern + length,
                      ONIG_OPTION_CAPTURE_GROUP, ONIG_ENCODING_UTF8,
                      ONIG_SYNTAX_DEFAULT, &info);
    if (*error != ONIG_NORMAL) return NULL;
    if (onig_number_of_captures(regex) >= FE_MAX_CAPTURE_GROUPS) {
        onig_free(regex);
        *error = FE_INVALID;
        return NULL;
    }
    return regex;
}

void fe_onig_free(void *regex) {
    if (regex) onig_free((OnigRegex)regex);
}

/* The caller owns the output array. Return positive group count (including
 * group zero), ONIG_MISMATCH, or a bounded search error. A fresh region and
 * parameter block are local to each invocation; no global limits mutation.
 */
int fe_onig_search(void *opaque, const unsigned char *text, size_t length,
                   size_t position, int32_t *output, size_t output_pairs) {
    if (!opaque || !text || !output || length > 8193 || position > length ||
        output_pairs < FE_MAX_CAPTURE_GROUPS) return FE_INVALID;
    OnigRegex regex = (OnigRegex)opaque;
    OnigRegion *region = onig_region_new();
    OnigMatchParam *params = onig_new_match_param();
    if (!region || !params) {
        if (region) onig_region_free(region, 1);
        if (params) onig_free_match_param(params);
        return FE_INVALID;
    }
    int result = onig_set_match_stack_limit_size_of_match_param(params, 32768);
    if (result == ONIG_NORMAL)
        result = onig_set_retry_limit_in_match_of_match_param(params, 12000);
    if (result == ONIG_NORMAL)
        result = onig_set_retry_limit_in_search_of_match_param(params, 24000);
    if (result == ONIG_NORMAL)
        result = onig_search_with_param(regex, text, text + length,
                 text + position, text + length, region, ONIG_OPTION_NONE, params);
    if (result >= 0) {
        if (region->num_regs <= 0 || (size_t)region->num_regs > output_pairs) {
            result = FE_INVALID;
        } else {
            result = region->num_regs;
            for (int i = 0; i < result; ++i) {
                output[2*i] = region->beg[i];
                output[2*i+1] = region->end[i];
            }
        }
    }
    onig_free_match_param(params);
    onig_region_free(region, 1);
    return result;
}
