// Makes a Wine game follow the Mac's default sound output.
//
// Wine's CoreAudio driver binds each stream to the device that was the
// default when the stream was opened, so a game kept playing on the speakers
// after headphones were connected. Hydra points the driver's AudioUnit
// dependency at this library (`sikarugir_audio.rs`), which passes everything
// on to the real AudioUnit, notes the streams opened on the default output
// and moves them when the default changes.
//
// A stream opened on another device was a choice made in the game, and stays
// there. The exception is a device that has been the default since the process
// started: games keep the device they found first and open new streams on it.

#include <AudioToolbox/AudioToolbox.h>
#include <CoreAudio/CoreAudio.h>
#include <dispatch/dispatch.h>
#include <dlfcn.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>

#define EXPORT __attribute__((visibility("default")))
#define MAX_STREAMS 256
#define MAX_DEFAULTS 32
#define RETRIES 5

struct stream {
    AudioUnit unit;
    AudioDeviceID device;
    bool initialized;
    bool started;
};

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static struct stream streams[MAX_STREAMS];
static AudioDeviceID defaults[MAX_DEFAULTS]; // every default seen, in order
static int default_count;
static pthread_once_t once = PTHREAD_ONCE_INIT;
static dispatch_queue_t queue;

// The functions this library replaces, from the framework itself.
static struct {
    __typeof__(&AudioUnitSetProperty) set_property;
    __typeof__(&AudioUnitInitialize) initialize;
    __typeof__(&AudioUnitUninitialize) uninitialize;
    __typeof__(&AudioOutputUnitStart) start;
    __typeof__(&AudioOutputUnitStop) stop;
    __typeof__(&AudioComponentInstanceDispose) dispose;
} real;

__attribute__((constructor)) static void find_real(void) {
    void *toolbox = dlopen(
        "/System/Library/Frameworks/AudioToolbox.framework/AudioToolbox",
        RTLD_LAZY | RTLD_FIRST);
    real.set_property = dlsym(toolbox, "AudioUnitSetProperty");
    real.initialize = dlsym(toolbox, "AudioUnitInitialize");
    real.uninitialize = dlsym(toolbox, "AudioUnitUninitialize");
    real.start = dlsym(toolbox, "AudioOutputUnitStart");
    real.stop = dlsym(toolbox, "AudioOutputUnitStop");
    real.dispose = dlsym(toolbox, "AudioComponentInstanceDispose");
}

static void debug(const char *what, AudioDeviceID device, OSStatus status) {
    static int enabled = -1;
    if (enabled < 0) enabled = getenv("HYDRA_AUDIO_FOLLOW_DEBUG") != NULL;
    if (enabled)
        fprintf(stderr, "hydra-audio-follow: %s device=%u status=%d\n", what,
                (unsigned)device, (int)status);
}

static AudioDeviceID current_default(void) {
    AudioObjectPropertyAddress address = {
        kAudioHardwarePropertyDefaultOutputDevice,
        kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
    AudioDeviceID device = kAudioObjectUnknown;
    UInt32 size = sizeof(device);
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &address, 0, NULL,
                                   &size, &device))
        return kAudioObjectUnknown;
    return device;
}

static bool was_default(AudioDeviceID device) {
    for (int i = 0; i < default_count; i++)
        if (defaults[i] == device) return true;
    return false;
}

static void remember_default(AudioDeviceID device) {
    if (device == kAudioObjectUnknown || was_default(device)) return;
    if (default_count == MAX_DEFAULTS) {
        for (int i = 1; i < MAX_DEFAULTS; i++) defaults[i - 1] = defaults[i];
        default_count--;
    }
    defaults[default_count++] = device;
}

static struct stream *find(AudioUnit unit) {
    for (int i = 0; i < MAX_STREAMS; i++)
        if (streams[i].unit == unit) return &streams[i];
    return NULL;
}

static OSStatus set_device(AudioUnit unit, AudioDeviceID device) {
    return real.set_property(unit, kAudioOutputUnitProperty_CurrentDevice,
                             kAudioUnitScope_Global, 0, &device,
                             sizeof(device));
}

// The unit keeps its format and its render callback; only the device changes.
static bool move(struct stream *stream, AudioDeviceID device) {
    if (stream->started) real.stop(stream->unit);
    if (stream->initialized) real.uninitialize(stream->unit);
    OSStatus status = set_device(stream->unit, device);
    if (!status && stream->initialized) status = real.initialize(stream->unit);
    if (!status && stream->started) status = real.start(stream->unit);
    debug("moved a stream to", device, status);
    if (!status) {
        stream->device = device;
        return true;
    }
    // Back to where it was: a stream that does not run hangs the game.
    real.uninitialize(stream->unit);
    status = set_device(stream->unit, stream->device);
    if (!status && stream->initialized) status = real.initialize(stream->unit);
    if (!status && stream->started) status = real.start(stream->unit);
    debug("put a stream back on", stream->device, status);
    return false;
}

// Headphones that just connected may refuse the first attempts.
static void follow_default(int retries) {
    bool moved = true;
    pthread_mutex_lock(&lock);
    AudioDeviceID device = current_default();
    if (device != kAudioObjectUnknown) {
        remember_default(device);
        for (int i = 0; i < MAX_STREAMS; i++)
            if (streams[i].unit && streams[i].device != device)
                moved &= move(&streams[i], device);
    }
    pthread_mutex_unlock(&lock);
    if (!moved && retries > 0)
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC), queue, ^{
            follow_default(retries - 1);
        });
}

static void start_following(void) {
    queue = dispatch_queue_create("gg.hydralauncher.audio-follow", NULL);
    pthread_mutex_lock(&lock);
    remember_default(current_default());
    pthread_mutex_unlock(&lock);
    AudioObjectPropertyAddress address = {
        kAudioHardwarePropertyDefaultOutputDevice,
        kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
    OSStatus status = AudioObjectAddPropertyListenerBlock(
        kAudioObjectSystemObject, &address, queue,
        ^(UInt32 count, const AudioObjectPropertyAddress *changed) {
            (void)count;
            (void)changed;
            follow_default(RETRIES);
        });
    debug("listening to the default output", current_default(), status);
}

static bool is_output_only_hal(AudioUnit unit) {
    AudioComponentDescription description;
    AudioComponent component = AudioComponentInstanceGetComponent(unit);
    if (!component || AudioComponentGetDescription(component, &description))
        return false;
    if (description.componentType != kAudioUnitType_Output ||
        description.componentSubType != kAudioUnitSubType_HALOutput)
        return false;
    UInt32 input = 0, size = sizeof(input);
    if (AudioUnitGetProperty(unit, kAudioOutputUnitProperty_EnableIO,
                             kAudioUnitScope_Input, 1, &input, &size))
        return false;
    return !input;
}

EXPORT OSStatus AudioUnitSetProperty(
    AudioUnit unit, AudioUnitPropertyID property, AudioUnitScope scope,
    AudioUnitElement element, const void *data, UInt32 size) {
    if (property != kAudioOutputUnitProperty_CurrentDevice || !data ||
        size != sizeof(AudioDeviceID) || !is_output_only_hal(unit))
        return real.set_property(unit, property, scope, element, data, size);

    pthread_once(&once, start_following);
    pthread_mutex_lock(&lock);
    AudioDeviceID asked = *(const AudioDeviceID *)data;
    AudioDeviceID now = current_default();
    remember_default(now);
    bool follow = now != kAudioObjectUnknown && was_default(asked);
    AudioDeviceID device = follow ? now : asked;
    OSStatus status =
        real.set_property(unit, property, scope, element, &device, size);
    if (status && device != asked) {
        // not ready yet: the next change moves the stream
        device = asked;
        status = real.set_property(unit, property, scope, element, &device, size);
    }
    struct stream *stream = find(unit);
    if (!status && follow) {
        if (!stream) stream = find(NULL);
        if (stream && stream->unit)
            stream->device = device;
        else if (stream)
            *stream = (struct stream){.unit = unit, .device = device};
    } else if (!status && stream) {
        *stream = (struct stream){0};
    }
    debug(follow ? "following with a stream on" : "left a stream on", device,
          status);
    pthread_mutex_unlock(&lock);
    return status;
}

// The state is noted under the lock, so a move never sees half of a change.
#define TRACK(name, function, field, value)                \
    EXPORT OSStatus name(AudioUnit unit) {                 \
        pthread_mutex_lock(&lock);                         \
        OSStatus status = real.function(unit);             \
        struct stream *stream = unit ? find(unit) : NULL;  \
        if (stream && !status) stream->field = value;      \
        pthread_mutex_unlock(&lock);                       \
        return status;                                     \
    }

TRACK(AudioUnitInitialize, initialize, initialized, true)
TRACK(AudioUnitUninitialize, uninitialize, initialized, false)
TRACK(AudioOutputUnitStart, start, started, true)
TRACK(AudioOutputUnitStop, stop, started, false)

EXPORT OSStatus AudioComponentInstanceDispose(AudioComponentInstance unit) {
    pthread_mutex_lock(&lock);
    struct stream *stream = unit ? find(unit) : NULL;
    if (stream) *stream = (struct stream){0};
    pthread_mutex_unlock(&lock);
    return real.dispose(unit);
}
