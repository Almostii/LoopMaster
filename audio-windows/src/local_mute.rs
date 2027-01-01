//! Windows 默认播放设备静音控制器（`IAudioEndpointVolume::SetMute`）。
//!
//! 典型场景：使用 Process Loopback 捕获本机软件声音并通过 VBAN / 无线监听发送到远端设备，
//! 同时不希望本机默认扬声器重复出声。
//!
//! 设计约束：
//! - 作用在 Windows 默认播放端点（`eRender` + `eConsole`）的硬件端点静音层，位于
//!   Process Loopback 采样点之后，因此静音本机扬声器不会影响进程回环捕获；
//! - 静音前记录 `(endpoint_id, was_muted_before)`：如果用户原本就已静音，恢复时不会误解除；
//! - 恢复时优先按记录的精确 `endpoint_id` 解除静音，即使期间默认设备发生切换也能准确还原；
//! - `Drop` 兜底自动恢复，避免异常退出遗留静音状态。

use std::sync::Mutex;

use super::WindowsAudioError;

#[derive(Clone, Debug, PartialEq, Eq)]
struct MutedEndpointRecord {
    endpoint_id: String,
    was_muted_before: bool,
}

trait EndpointMuteBackend: Send + Sync {
    /// 静音当前默认播放端点并返回其端点 ID 与静音前状态。
    fn mute_default_render(&self) -> Result<MutedEndpointRecord, WindowsAudioError>;

    /// 解除指定端点的静音（端点已消失时允许回退当前默认播放端点）。
    fn unmute_endpoint(&self, endpoint_id: &str) -> Result<(), WindowsAudioError>;
}

struct PlatformMuteBackend;

impl EndpointMuteBackend for PlatformMuteBackend {
    fn mute_default_render(&self) -> Result<MutedEndpointRecord, WindowsAudioError> {
        #[cfg(not(windows))]
        {
            Err(WindowsAudioError::UnsupportedPlatform)
        }
        #[cfg(windows)]
        {
            windows_mute_default_render()
        }
    }

    fn unmute_endpoint(&self, endpoint_id: &str) -> Result<(), WindowsAudioError> {
        #[cfg(not(windows))]
        {
            let _ = endpoint_id;
            Err(WindowsAudioError::UnsupportedPlatform)
        }
        #[cfg(windows)]
        {
            windows_unmute_endpoint(endpoint_id)
        }
    }
}

/// Windows 默认播放设备静音生命周期控制器（支持幂等静音、精确还原与 Drop 兜底）。
pub struct DefaultRenderMuteController {
    state: Mutex<Option<MutedEndpointRecord>>,
    backend: Box<dyn EndpointMuteBackend>,
}

impl Default for DefaultRenderMuteController {
    fn default() -> Self {
        Self::new()
    }
}

impl DefaultRenderMuteController {
    /// 创建生产环境控制器（调用 Windows Core Audio `IAudioEndpointVolume`）。
    pub fn new() -> Self {
        Self {
            state: Mutex::new(None),
            backend: Box::new(PlatformMuteBackend),
        }
    }

    #[cfg(test)]
    fn with_backend(backend: Box<dyn EndpointMuteBackend>) -> Self {
        Self {
            state: Mutex::new(None),
            backend,
        }
    }

    /// 幂等地静音当前 Windows 默认播放设备。
    ///
    /// 已处于接管状态时直接返回 `Ok(true)`，不重复写入或覆盖原始 `was_muted_before`。
    pub fn engage(&self) -> Result<bool, WindowsAudioError> {
        let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if guard.is_some() {
            return Ok(true);
        }
        let record = self.backend.mute_default_render()?;
        *guard = Some(record);
        Ok(true)
    }

    /// 幂等地恢复本机默认播放设备到接管前的静音状态。
    ///
    /// 若接管前用户已手动静音，仅清除接管标记而不解除静音。
    pub fn restore(&self) -> Result<(), WindowsAudioError> {
        let record = self.state.lock().unwrap_or_else(|p| p.into_inner()).take();
        let Some(record) = record else {
            return Ok(());
        };
        if record.was_muted_before {
            return Ok(());
        }
        self.backend.unmute_endpoint(&record.endpoint_id)
    }

    /// 当前是否处于静音接管状态。
    pub fn is_engaged(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
    }
}

impl Drop for DefaultRenderMuteController {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

#[cfg(windows)]
struct ComGuard {
    should_uninitialize: bool,
}

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninitialize {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(windows)]
fn init_com_mta() -> Result<ComGuard, WindowsAudioError> {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.0;
    if hr < 0 && hr as u32 != 0x80010106 {
        return Err(WindowsAudioError::ComInitialization { hresult: hr });
    }
    Ok(ComGuard {
        should_uninitialize: hr == 0 || hr == 1,
    })
}

#[cfg(windows)]
fn windows_mute_default_render() -> Result<MutedEndpointRecord, WindowsAudioError> {
    use super::{get_endpoint_id, hresult_error};
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    let _com = init_com_mta()?;
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| hresult_error("CoCreateInstance(MMDeviceEnumerator)", None, e))?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
        .map_err(|e| hresult_error("IMMDeviceEnumerator::GetDefaultAudioEndpoint", None, e))?;
    let endpoint_id = unsafe { get_endpoint_id(&device) }?;
    let volume: IAudioEndpointVolume =
        unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|e| {
            hresult_error(
                "IMMDevice::Activate(IAudioEndpointVolume)",
                Some(endpoint_id.clone()),
                e,
            )
        })?;
    let was_muted_before = unsafe { volume.GetMute() }
        .map_err(|e| {
            hresult_error(
                "IAudioEndpointVolume::GetMute",
                Some(endpoint_id.clone()),
                e,
            )
        })?
        .as_bool();
    if !was_muted_before {
        unsafe { volume.SetMute(true, std::ptr::null()) }.map_err(|e| {
            hresult_error(
                "IAudioEndpointVolume::SetMute(true)",
                Some(endpoint_id.clone()),
                e,
            )
        })?;
    }
    Ok(MutedEndpointRecord {
        endpoint_id,
        was_muted_before,
    })
}

#[cfg(windows)]
fn windows_unmute_endpoint(endpoint_id: &str) -> Result<(), WindowsAudioError> {
    use super::hresult_error;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    let _com = init_com_mta()?;
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| hresult_error("CoCreateInstance(MMDeviceEnumerator)", None, e))?;

    let wide_id: Vec<u16> = endpoint_id.encode_utf16().chain(Some(0)).collect();
    let device = unsafe { enumerator.GetDevice(windows::core::PCWSTR(wide_id.as_ptr())) }
        .or_else(|_| unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) })
        .map_err(|e| {
            hresult_error(
                "IMMDeviceEnumerator::GetDevice(restore)",
                Some(endpoint_id.to_owned()),
                e,
            )
        })?;

    let volume: IAudioEndpointVolume =
        unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|e| {
            hresult_error(
                "IMMDevice::Activate(IAudioEndpointVolume)",
                Some(endpoint_id.to_owned()),
                e,
            )
        })?;
    unsafe { volume.SetMute(false, std::ptr::null()) }.map_err(|e| {
        hresult_error(
            "IAudioEndpointVolume::SetMute(false)",
            Some(endpoint_id.to_owned()),
            e,
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex as StdMutex};

    #[derive(Default)]
    struct MockState {
        default_id: String,
        muted_before: bool,
        mute_calls: usize,
        unmute_calls: Vec<String>,
    }

    struct MockBackend(Arc<StdMutex<MockState>>);

    impl EndpointMuteBackend for MockBackend {
        fn mute_default_render(&self) -> Result<MutedEndpointRecord, WindowsAudioError> {
            let mut s = self.0.lock().unwrap();
            s.mute_calls += 1;
            Ok(MutedEndpointRecord {
                endpoint_id: s.default_id.clone(),
                was_muted_before: s.muted_before,
            })
        }

        fn unmute_endpoint(&self, endpoint_id: &str) -> Result<(), WindowsAudioError> {
            self.0
                .lock()
                .unwrap()
                .unmute_calls
                .push(endpoint_id.to_owned());
            Ok(())
        }
    }

    #[test]
    fn engage_mutes_and_restore_unmutes_exact_endpoint() {
        let state = Arc::new(StdMutex::new(MockState {
            default_id: "speaker-1".into(),
            muted_before: false,
            ..Default::default()
        }));
        let ctrl =
            DefaultRenderMuteController::with_backend(Box::new(MockBackend(Arc::clone(&state))));

        assert!(!ctrl.is_engaged());
        assert!(ctrl.engage().unwrap());
        assert!(ctrl.is_engaged());

        // 模拟期间默认设备切换到另一台设备，仍应精确恢复当初静音的 speaker-1
        state.lock().unwrap().default_id = "headset-2".into();

        ctrl.restore().unwrap();
        assert!(!ctrl.is_engaged());
        let s = state.lock().unwrap();
        assert_eq!(s.mute_calls, 1);
        assert_eq!(s.unmute_calls, vec!["speaker-1".to_owned()]);
    }

    #[test]
    fn engage_preserves_preexisting_mute_on_restore() {
        let state = Arc::new(StdMutex::new(MockState {
            default_id: "speaker-1".into(),
            muted_before: true,
            ..Default::default()
        }));
        let ctrl =
            DefaultRenderMuteController::with_backend(Box::new(MockBackend(Arc::clone(&state))));

        assert!(ctrl.engage().unwrap());
        ctrl.restore().unwrap();
        assert!(!ctrl.is_engaged());
        let s = state.lock().unwrap();
        assert_eq!(s.mute_calls, 1);
        assert!(s.unmute_calls.is_empty());
    }

    #[test]
    fn engage_and_restore_are_idempotent() {
        let state = Arc::new(StdMutex::new(MockState {
            default_id: "speaker-1".into(),
            muted_before: false,
            ..Default::default()
        }));
        let ctrl =
            DefaultRenderMuteController::with_backend(Box::new(MockBackend(Arc::clone(&state))));

        assert!(ctrl.engage().unwrap());
        assert!(ctrl.engage().unwrap());
        ctrl.restore().unwrap();
        ctrl.restore().unwrap();

        let s = state.lock().unwrap();
        assert_eq!(s.mute_calls, 1);
        assert_eq!(s.unmute_calls.len(), 1);
    }

    #[test]
    fn drop_restores_muted_endpoint() {
        let state = Arc::new(StdMutex::new(MockState {
            default_id: "speaker-drop".into(),
            muted_before: false,
            ..Default::default()
        }));
        {
            let ctrl = DefaultRenderMuteController::with_backend(Box::new(MockBackend(
                Arc::clone(&state),
            )));
            assert!(ctrl.engage().unwrap());
        }
        let s = state.lock().unwrap();
        assert_eq!(s.unmute_calls, vec!["speaker-drop".to_owned()]);
    }
}
