/* SPDX-License-Identifier: GPL-3.0-or-later */
/* Compile api.c here so we can identify the selected channel exactly. The
 * public channel indices can change and two channels can have equal pitch. */
#include "src/api.c"

typedef struct {
    vail_api *api;
    vail_iq *iq;
} Receiver;

typedef struct {
    int32_t frame, hz, wpm;
    float confidence;
    uint8_t ch, space;
} Letter;

void tdigi_vail_free(Receiver *r)
{
    if (!r) return;
    API_Free(r->api);
    if (r->iq) vail_iq_free(r->iq);
    free(r);
}

Receiver *tdigi_vail_new(void)
{
    Receiver *r = calloc(1, sizeof *r);
    if (!r) return NULL;
    r->api = API_New();
    r->iq = vail_iq_new(12000);
    if (!r->api || !r->iq || vail_iq_bins(r->iq) != 1536) {
        tdigi_vail_free(r);
        return NULL;
    }
    return r;
}

int tdigi_vail_hop(const Receiver *r) { return vail_iq_hop(r->iq); }

void tdigi_vail_feed(Receiver *r, const float *mono)
{
    float iq[2 * 128] = {0};
    int i, hop = vail_iq_hop(r->iq);
    if (hop > 128) return;
    for (i = 0; i < hop; i++) iq[2*i] = mono[i];
    vail_iq_process(r->iq, iq);
    /* Bin 26 above DC is the default 203.125 Hz start of Vail's audio grid. */
    API_FeedBins(r->api, vail_iq_complex(r->iq) + 2 * (1536 / 2 + 26), 0);
}

void tdigi_vail_flush(Receiver *r) { API_Flush(r->api, VAIL_FE_DELAY); }

int tdigi_vail_read(const Receiver *r, int after, Letter *out, int cap)
{
    const Channel *c = r->api->bcm.currentChannel;
    int i, n = 0;
    if (!c || !c->joint) return 0;
    const Msg *m = c->msgA;
    for (i = m->count; i > 0 && jbm_frame(c, m->chars[i-1].elementOrdinal) > after; i--) {}
    for (; i < m->count && n < cap; i++) {
        const Char *a = &m->chars[i];
        Letter *l = &out[n++];
        l->frame = jbm_frame(c, a->elementOrdinal);
        l->hz = host_pitch(a->bin);
        l->wpm = API_Wpm(r->api);
        l->confidence = a->confidence;
        l->ch = a->charCode;
        l->space = i > 0 && m->chars[i-1].wordEnd != WE_NONE;
    }
    return n;
}
