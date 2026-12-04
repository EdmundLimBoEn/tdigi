// SPDX-License-Identifier: GPL-3.0-or-later
// Test-only deterministic Box-Muller generator. Not linked into jt9.
#include <math.h>
#include <stdlib.h>

void sgran_(void) {
    srand(260924);
}

float gran_(void) {
    const double u = ((double)rand() + 1.0) / ((double)RAND_MAX + 2.0);
    const double v = ((double)rand() + 1.0) / ((double)RAND_MAX + 2.0);
    return (float)(sqrt(-2.0 * log(u)) * cos(6.283185307179586 * v));
}
