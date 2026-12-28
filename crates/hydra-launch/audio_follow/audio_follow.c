// Makes a Wine game follow the Mac's default sound output.
//
// Wine's CoreAudio driver binds each stream to the device that was the
// default when the stream was opened, so a game kept playing on the speakers
// after headphones were connected. Hydra points the driver's AudioUnit
// dependency at this library (`sikarugir_audio.rs`), which passes everything
// on to the real AudioUnit, notes the streams opened on the default output
// and moves them when the default changes.
//
// It looks at the default twice a second instead of waiting for CoreAudio's
// notice of the change: a game Hydra had suspended (`pause_in_background.sh`)
// while the output was switched did not act on it.
//
// What it does is in the system log:
//   log show --last 10m --predicate 'subsystem == "gg.hydralauncher.audio-follow"'
//
// A stream opened on another device was a choice made in the game, and stays
// there. The exception is a device that has been the default since the process
// started: games keep the device they found first and open new streams on it.

#include <AudioToolbox/AudioToolbox.h>
#include <CoreAudio/CoreAudio.h>
#include <dlfcn.h>
#include <os/log.h>
#include <pthread.h>
#include <signal.h>
#include <stdbool.h>
#include <unistd.h>

#define EXPORT __attribute__((visibility("default")))
#define MAX_STREAMS 256
#define MAX_DEFAULTS 32
#define ATTEMPTS 10
#define INTERVAL_US 500000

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

static void note(const char *what, AudioDeviceID device, OSStatus status) {
    static os_log_t log;
    if (!log) log = os_log_create("gg.hydralauncher.audio-follow", "stream");
    os_log(log, "%{public}s %u (status %d)", what, (unsigned)device, (int)status);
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
    note("moving a stream to", device, status);
    if (!status) {
        stream->device = device;
        return true;
    }
    // Back to where it was: a stream that does not run hangs the game.
    real.uninitialize(stream->unit);
    status = set_device(stream->unit, stream->device);
    if (!status && stream->initialized) status = real.initialize(stream->unit);
    if (!status && stream->started) status = real.start(stream->unit);
    note("could not move; put the stream back on", stream->device, status);
    return false;
}

static void *follow_default(void *unused) {
    (void)unused;
    // Wine's signal handlers expect a Wine thread.
    sigset_t all;
    sigfillset(&all);
    pthread_sigmask(SIG_SETMASK, &all, NULL);
    pthread_setname_np("hydra-audio-follow");

    AudioDeviceID last = kAudioObjectUnknown;
    int attempts = ATTEMPTS;
    for (;; usleep(INTERVAL_US)) {
        AudioDeviceID device = current_default();
        if (device == kAudioObjectUnknown) continue;
        if (device != last) {
            note("the default output is", device, 0);
            last = device;
            attempts = ATTEMPTS;
        }
        // Headphones that just connected may refuse the first attempts.
        if (!attempts) continue;
        bool moved = true;
        pthread_mutex_lock(&lock);
        remember_default(device);
        for (int i = 0; i < MAX_STREAMS; i++)
            if (streams[i].unit && streams[i].device != device)
                moved &= move(&streams[i], device);
        pthread_mutex_unlock(&lock);
        attempts = moved ? ATTEMPTS : attempts - 1;
    }
    return NULL;
}

static void start_following(void) {
    pthread_mutex_lock(&lock);
    remember_default(current_default());
    pthread_mutex_unlock(&lock);
    pthread_t thread;
    int error = pthread_create(&thread, NULL, follow_default, NULL);
    if (error)
        note("no thread to follow the default output", 0, error);
    else
        pthread_detach(thread);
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
        // not ready yet, but the stream has to open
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
    note(follow ? "following with a stream on" : "left a stream on", device,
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
