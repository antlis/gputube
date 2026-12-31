// Optional X11 observer for frame_trace.py. See docs/research/gpu-video-textures.md.
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <xcb/present.h>

int main(int argc, char **argv) {
    char *end = NULL;
    unsigned long window = argc == 2 ? strtoul(argv[1], &end, 0) : 0;
    if (!window || window > UINT32_MAX || *end) {
        fprintf(stderr, "usage: %s WINDOW_ID\n", argv[0]);
        return 1;
    }
    xcb_connection_t *c = xcb_connect(NULL, NULL);
    if (xcb_connection_has_error(c)) {
        fprintf(stderr, "Cannot open X display\n");
        return 1;
    }
    xcb_present_query_version_reply_t *version = xcb_present_query_version_reply(
        c, xcb_present_query_version(c, 1, 0), NULL);
    if (!version) {
        fprintf(stderr, "X Present unavailable\n");
        return 1;
    }
    free(version);
    uint32_t id = xcb_generate_id(c);
    xcb_generic_error_t *error = xcb_request_check(c, xcb_present_select_input_checked(
        c, id, window, XCB_PRESENT_EVENT_MASK_COMPLETE_NOTIFY));
    if (error) {
        fprintf(stderr, "Present selection failed (%u)\n", error->error_code);
        return 1;
    }
    setvbuf(stdout, NULL, _IOLBF, 0);
    xcb_generic_event_t *event;
    while ((event = xcb_wait_for_event(c))) {
        xcb_present_complete_notify_event_t *e = (void *)event;
        if ((event->response_type & 127) == XCB_GE_GENERIC &&
            e->event_type == XCB_PRESENT_COMPLETE_NOTIFY && e->event == id &&
            e->kind == XCB_PRESENT_COMPLETE_KIND_PIXMAP) {
            struct timespec time;
            clock_gettime(CLOCK_MONOTONIC, &time);
            printf("%.6f %" PRIu64 " %" PRIu64 " %u %u\n", time.tv_sec + time.tv_nsec / 1e9,
                   e->ust, e->msc, e->mode, e->serial);
        }
        free(event);
    }
    xcb_disconnect(c);
    return 0;
}
