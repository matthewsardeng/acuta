use crate::audio::{
    pcm_bytes_to_f32_interleaved, AudioCaptureConfig, AudioCaptureError, AudioCaptureKind,
    AudioCaptureSource, AudioDeviceInfo, AudioPacket, AudioPcmFormat, AudioStreamFormat,
};
use std::ffi::c_void;
use std::time::Duration;
use windows::core::{w, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{
    CloseHandle, E_ACCESSDENIED, HANDLE, RPC_E_CHANGED_MODE, S_FALSE,
};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE_ACTIVE,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVE_FORMAT_PCM,
};
use windows::Win32::Media::KernelStreaming::KSDATAFORMAT_SUBTYPE_PCM;
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
    WaitForSingleObject,
};

const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const AUDCLNT_E_DEVICE_INVALIDATED: i32 = 0x8889_0004_u32 as i32;

pub fn ensure_com_mta() -> Result<(), AudioCaptureError> {
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_ok() || hr == S_FALSE || hr == RPC_E_CHANGED_MODE {
        Ok(())
    } else {
        Err(AudioCaptureError::Platform(format!(
            "CoInitializeEx(COINIT_MULTITHREADED) failed: {hr:?}"
        )))
    }
}

struct CoTaskMemGuard(*mut c_void);

impl Drop for CoTaskMemGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CoTaskMemFree(Some(self.0)) };
        }
    }
}

fn read_device_id(device: &IMMDevice) -> Result<String, AudioCaptureError> {
    let raw: PWSTR = unsafe { device.GetId() }
        .map_err(|e| AudioCaptureError::Platform(format!("IMMDevice::GetId failed: {e}")))?;
    let _guard = CoTaskMemGuard(raw.0.cast::<c_void>());
    unsafe { raw.to_string() }
        .map_err(|e| AudioCaptureError::Platform(format!("invalid UTF-16 device ID: {e}")))
}

fn read_device_friendly_name(device: &IMMDevice, fallback_id: &str) -> String {
    let store = match unsafe { device.OpenPropertyStore(STGM_READ) } {
        Ok(s) => s,
        Err(_) => return fallback_id.to_string(),
    };
    let prop = match unsafe { store.GetValue(&PKEY_Device_FriendlyName) } {
        Ok(p) => p,
        Err(_) => return fallback_id.to_string(),
    };
    let name = prop.to_string();
    if name.trim().is_empty() {
        fallback_id.to_string()
    } else {
        name
    }
}

fn map_wasapi_err(op: &str, err: windows::core::Error) -> AudioCaptureError {
    let code = err.code();
    if code.0 == AUDCLNT_E_DEVICE_INVALIDATED {
        AudioCaptureError::DeviceInvalidated
    } else if code == E_ACCESSDENIED {
        AudioCaptureError::AccessDenied(format!("{op}: {err}"))
    } else {
        AudioCaptureError::Platform(format!("{op}: {err}"))
    }
}

pub fn enumerate_audio_devices(
    kind: AudioCaptureKind,
) -> Result<Vec<AudioDeviceInfo>, AudioCaptureError> {
    ensure_com_mta()?;
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(|e| {
            AudioCaptureError::Platform(format!("CoCreateInstance(MMDeviceEnumerator) failed: {e}"))
        })?;

    let flow = match kind {
        AudioCaptureKind::SystemLoopback => eRender,
        AudioCaptureKind::Microphone => eCapture,
    };

    let default_id = unsafe { enumerator.GetDefaultAudioEndpoint(flow, eConsole) }
        .ok()
        .and_then(|d| read_device_id(&d).ok());

    let collection = unsafe { enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) }
        .map_err(|e| AudioCaptureError::Platform(format!("EnumAudioEndpoints failed: {e}")))?;
    let count = unsafe { collection.GetCount() }
        .map_err(|e| AudioCaptureError::Platform(format!("IMMDeviceCollection::GetCount: {e}")))?;

    let mut devices = Vec::with_capacity(count as usize);
    for idx in 0..count {
        let Ok(dev) = (unsafe { collection.Item(idx) }) else {
            continue;
        };
        let Ok(id) = read_device_id(&dev) else {
            continue;
        };
        let name = read_device_friendly_name(&dev, &id);
        let is_default = default_id.as_deref() == Some(id.as_str());
        devices.push(AudioDeviceInfo {
            id,
            name,
            kind,
            is_default,
        });
    }

    Ok(devices)
}

unsafe fn parse_mix_format(
    pwfx: *const WAVEFORMATEX,
) -> Result<AudioStreamFormat, AudioCaptureError> {
    if pwfx.is_null() {
        return Err(AudioCaptureError::UnsupportedFormat(
            "GetMixFormat returned null".to_string(),
        ));
    }
    let wf = ptr_read_unaligned(pwfx);
    let sample_rate = wf.nSamplesPerSec;
    let channels = wf.nChannels;
    let bits = wf.wBitsPerSample;

    if sample_rate == 0 || channels == 0 {
        return Err(AudioCaptureError::UnsupportedFormat(format!(
            "invalid mix format {sample_rate} Hz / {channels} ch"
        )));
    }

    let pcm_format = match u32::from(wf.wFormatTag) {
        WAVE_FORMAT_IEEE_FLOAT if bits == 32 => AudioPcmFormat::F32,
        WAVE_FORMAT_PCM => match bits {
            16 => AudioPcmFormat::I16,
            24 => AudioPcmFormat::I24,
            32 => AudioPcmFormat::I32,
            _ => {
                return Err(AudioCaptureError::UnsupportedFormat(format!(
                    "unsupported PCM bit depth: {bits}"
                )));
            }
        },
        tag if tag == u32::from(WAVE_FORMAT_EXTENSIBLE) => {
            let ext = ptr_read_unaligned(pwfx.cast::<WAVEFORMATEXTENSIBLE>());
            let sub = ext.SubFormat;
            if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && bits == 32 {
                AudioPcmFormat::F32
            } else if sub == KSDATAFORMAT_SUBTYPE_PCM {
                match bits {
                    16 => AudioPcmFormat::I16,
                    24 => AudioPcmFormat::I24,
                    32 => AudioPcmFormat::I32,
                    _ => {
                        return Err(AudioCaptureError::UnsupportedFormat(format!(
                            "unsupported extensible PCM bit depth: {bits}"
                        )));
                    }
                }
            } else {
                return Err(AudioCaptureError::UnsupportedFormat(format!(
                    "unsupported WAVEFORMATEXTENSIBLE subformat {sub:?} ({bits} bits)"
                )));
            }
        }
        other => {
            return Err(AudioCaptureError::UnsupportedFormat(format!(
                "unsupported WAVEFORMATEX tag: {other:#x}"
            )));
        }
    };

    Ok(AudioStreamFormat {
        sample_rate,
        channels,
        pcm_format,
    })
}

#[inline]
unsafe fn ptr_read_unaligned<T>(ptr: *const T) -> T {
    std::ptr::read_unaligned(ptr)
}

pub struct WasapiAudioSource {
    kind: AudioCaptureKind,
    device_name: String,
    format: AudioStreamFormat,
    audio_client: IAudioClient,
    capture_client: IAudioCaptureClient,
    event_handle: Option<HANDLE>,
    mmcss_handle: Option<HANDLE>,
    started: bool,
}

unsafe impl Send for WasapiAudioSource {}

impl WasapiAudioSource {
    pub fn open(config: AudioCaptureConfig) -> Result<Self, AudioCaptureError> {
        ensure_com_mta()?;

        let enumerator: IMMDeviceEnumerator = unsafe {
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        }
        .map_err(|e| {
            AudioCaptureError::Platform(format!("CoCreateInstance(MMDeviceEnumerator) failed: {e}"))
        })?;

        let flow = match config.kind {
            AudioCaptureKind::SystemLoopback => eRender,
            AudioCaptureKind::Microphone => eCapture,
        };

        let device: IMMDevice = match &config.device_id {
            Some(id) => {
                let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
                unsafe { enumerator.GetDevice(windows::core::PCWSTR(wide.as_ptr())) }
                    .map_err(|e| AudioCaptureError::DeviceNotFound(format!("{id}: {e}")))?
            }
            None => unsafe { enumerator.GetDefaultAudioEndpoint(flow, eConsole) }.map_err(|e| {
                AudioCaptureError::DeviceNotFound(format!(
                    "default {:?} endpoint: {e}",
                    config.kind
                ))
            })?,
        };

        let id = read_device_id(&device)?;
        let device_name = read_device_friendly_name(&device, &id);

        let audio_client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
            .map_err(|e| map_wasapi_err("IMMDevice::Activate(IAudioClient)", e))?;

        let pwfx = unsafe { audio_client.GetMixFormat() }
            .map_err(|e| map_wasapi_err("IAudioClient::GetMixFormat", e))?;
        let _wfx_guard = CoTaskMemGuard(pwfx.cast::<c_void>());
        let format = unsafe { parse_mix_format(pwfx) }?;

        let buffer_duration_hns = i64::from(config.buffer_duration_ms.clamp(20, 1000)) * 10_000;

        let (stream_flags, event_handle) = match config.kind {
            AudioCaptureKind::SystemLoopback => (AUDCLNT_STREAMFLAGS_LOOPBACK, None),
            AudioCaptureKind::Microphone => {
                let evt = unsafe { CreateEventW(None, false, false, None) }.map_err(|e| {
                    AudioCaptureError::Platform(format!("CreateEventW failed: {e}"))
                })?;
                (AUDCLNT_STREAMFLAGS_EVENTCALLBACK, Some(evt))
            }
        };

        if let Err(err) = unsafe {
            audio_client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                stream_flags,
                buffer_duration_hns,
                0,
                pwfx,
                None,
            )
        } {
            if let Some(evt) = event_handle {
                unsafe {
                    let _ = CloseHandle(evt);
                }
            }
            return Err(map_wasapi_err("IAudioClient::Initialize", err));
        }

        if let Some(evt) = event_handle {
            if let Err(err) = unsafe { audio_client.SetEventHandle(evt) } {
                unsafe {
                    let _ = CloseHandle(evt);
                }
                return Err(map_wasapi_err("IAudioClient::SetEventHandle", err));
            }
        }

        let capture_client: IAudioCaptureClient = match unsafe { audio_client.GetService() } {
            Ok(c) => c,
            Err(err) => {
                if let Some(evt) = event_handle {
                    unsafe {
                        let _ = CloseHandle(evt);
                    }
                }
                return Err(map_wasapi_err(
                    "IAudioClient::GetService(IAudioCaptureClient)",
                    err,
                ));
            }
        };

        Ok(Self {
            kind: config.kind,
            device_name,
            format,
            audio_client,
            capture_client,
            event_handle,
            mmcss_handle: None,
            started: false,
        })
    }

    fn revert_mmcss(&mut self) {
        if let Some(handle) = self.mmcss_handle.take() {
            unsafe {
                let _ = AvRevertMmThreadCharacteristics(handle);
            }
        }
    }
}

impl AudioCaptureSource for WasapiAudioSource {
    fn format(&self) -> AudioStreamFormat {
        self.format
    }

    fn device_name(&self) -> &str {
        &self.device_name
    }

    fn kind(&self) -> AudioCaptureKind {
        self.kind
    }

    fn start(&mut self) -> Result<(), AudioCaptureError> {
        if self.started {
            return Ok(());
        }

        let mut task_index = 0u32;
        if let Ok(handle) =
            unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task_index) }
        {
            if !handle.is_invalid() {
                self.mmcss_handle = Some(handle);
            }
        }
        unsafe { self.audio_client.Start() }
            .map_err(|e| map_wasapi_err("IAudioClient::Start", e))?;
        self.started = true;
        Ok(())
    }

    fn stop(&mut self) -> Result<(), AudioCaptureError> {
        if self.started {
            self.started = false;
            let _ = unsafe { self.audio_client.Stop() };
        }
        self.revert_mmcss();
        Ok(())
    }

    fn next_packet(&mut self, timeout: Duration) -> Result<Option<AudioPacket>, AudioCaptureError> {
        if !self.started {
            return Err(AudioCaptureError::NotStarted);
        }

        let mut next_frames = unsafe { self.capture_client.GetNextPacketSize() }
            .map_err(|e| map_wasapi_err("IAudioCaptureClient::GetNextPacketSize", e))?;

        if next_frames == 0 {
            if let Some(evt) = self.event_handle {
                let ms = timeout.as_millis().min(u128::from(u32::MAX)) as u32;
                unsafe {
                    let _ = WaitForSingleObject(evt, ms);
                }
            } else {
                let sleep_dur = timeout.min(Duration::from_millis(10));
                if !sleep_dur.is_zero() {
                    std::thread::sleep(sleep_dur);
                }
            }
            next_frames = unsafe { self.capture_client.GetNextPacketSize() }
                .map_err(|e| map_wasapi_err("IAudioCaptureClient::GetNextPacketSize", e))?;
            if next_frames == 0 {
                return Ok(None);
            }
        }

        let mut data_ptr: *mut u8 = std::ptr::null_mut();
        let mut num_frames = 0u32;
        let mut flags = 0u32;
        let mut dev_pos = 0u64;
        let mut qpc_pos = 0u64;

        unsafe {
            self.capture_client.GetBuffer(
                &mut data_ptr,
                &mut num_frames,
                &mut flags,
                Some(&mut dev_pos),
                Some(&mut qpc_pos),
            )
        }
        .map_err(|e| map_wasapi_err("IAudioCaptureClient::GetBuffer", e))?;

        let silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0 || data_ptr.is_null();
        let discontinuity = (flags & (AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32)) != 0;
        let timestamp_error = (flags & (AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32)) != 0;

        let channels = usize::from(self.format.channels);
        let frames = num_frames as usize;
        let byte_len = frames
            .saturating_mul(channels)
            .saturating_mul(self.format.pcm_format.bytes_per_sample());

        let mut samples_f32 = Vec::new();
        let raw_slice: &[u8] = if silent || byte_len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(data_ptr, byte_len) }
        };
        pcm_bytes_to_f32_interleaved(
            raw_slice,
            frames,
            channels,
            self.format.pcm_format,
            silent,
            &mut samples_f32,
        );

        let release_res = unsafe { self.capture_client.ReleaseBuffer(num_frames) }
            .map_err(|e| map_wasapi_err("IAudioCaptureClient::ReleaseBuffer", e));
        release_res?;

        Ok(Some(AudioPacket {
            samples_f32,
            frames: num_frames,
            qpc_pos_100ns: qpc_pos,
            silent,
            discontinuity,
            timestamp_error,
        }))
    }
}

impl Drop for WasapiAudioSource {
    fn drop(&mut self) {
        let _ = self.stop();
        if let Some(evt) = self.event_handle.take() {
            unsafe {
                let _ = CloseHandle(evt);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumerate_audio_devices_succeeds_without_error() {
        let render = enumerate_audio_devices(AudioCaptureKind::SystemLoopback)
            .expect("enumerate render endpoints");
        let capture = enumerate_audio_devices(AudioCaptureKind::Microphone)
            .expect("enumerate capture endpoints");

        for dev in render.iter().chain(capture.iter()) {
            assert!(!dev.id.is_empty());
            assert!(!dev.name.is_empty());
        }
    }
}
