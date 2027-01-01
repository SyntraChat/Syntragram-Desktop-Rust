/* Test-only SDL2 shim. It has no device access and emits one second of silent PCM. */
#include <stdint.h>
#include <stddef.h>

typedef struct {
    int frequency;
    uint16_t format;
    uint8_t channels, silence;
    uint16_t samples, padding;
    uint32_t size;
    void (*callback)(void *, uint8_t *, int);
    void *userdata;
} AudioSpec;

static AudioSpec capture;
static int state;

const char *syntragram_fixture_capture_identity(void) {
    return "synthetic-silence-only";
}

int SDL_InitSubSystem(uint32_t flags) {
    return flags == 0x10 ? 0 : -1;
}

uint32_t SDL_OpenAudioDevice(const char *name, int is_capture, const AudioSpec *wanted,
                             AudioSpec *obtained, int changes) {
    (void)obtained;
    if (name != NULL || changes != 0 || !is_capture || wanted == NULL ||
        wanted->frequency != 48000 || wanted->format != 0x8010 ||
        wanted->channels != 1 || wanted->callback == NULL || state != 0) {
        return 0;
    }
    capture = *wanted;
    state = 2;
    return 1;
}

void SDL_PauseAudioDevice(uint32_t device, int pause_on) {
    if (device != 1 || state != 2 || pause_on) {
        return;
    }
    static int16_t silence[48000];
    state = 1;
    capture.callback(capture.userdata, (uint8_t *)silence, (int)sizeof(silence));
}

int SDL_GetAudioDeviceStatus(uint32_t device) {
    return device == 1 ? state : 0;
}

void SDL_CloseAudioDevice(uint32_t device) {
    if (device == 1) {
        capture = (AudioSpec){0};
        state = 0;
    }
}

void SDL_QuitSubSystem(uint32_t flags) {
    (void)flags;
}
