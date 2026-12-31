use super::*;
use store::VideoRendering::{self, *};

pub(super) const SEARCH: &str =
    "renderer rendering mode automatic gpu textures native mpv compatibility overlays hdr";

impl VideoRendering {
    pub(super) const MODES: [Self; 3] = [Automatic, GpuTextures, Native];

    pub(super) fn label(self) -> &'static str {
        match self {
            Automatic => "Automatic",
            GpuTextures => "GPU textures",
            Native => "Native mpv",
        }
    }

    pub(super) fn description(self) -> &'static str {
        match self {
            Automatic => {
                "Uses GPU textures on tested Linux hardware (Intel UHD 620). Other devices use native mpv."
            }
            GpuTextures => {
                "Draws video inside the app so menus can open over it. Experimental on Linux. HDR and rendering failures use native mpv."
            }
            Native => {
                "Uses a separate video surface for compatibility. Some menus may hide the video. Hardware decoding is still available."
            }
        }
    }
}

fn environment(value: &str) -> Option<VideoRendering> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" => Some(GpuTextures),
        "0" | "false" | "off" | "no" => Some(Native),
        _ => None,
    }
}

/// Keep overrides separate from the preference written to settings.json.
pub(super) struct RendererSupport {
    pub(super) forced: Option<VideoRendering>,
    pub(super) device: Option<String>,
    software: bool,
    linux: bool,
}

impl RendererSupport {
    pub(super) fn detect(window: &Window) -> Self {
        let specs = window.gpu_specs();
        Self {
            forced: std::env::var("GPUTUBE_GPU_VIDEO")
                .ok()
                .as_deref()
                .and_then(environment),
            software: specs.as_ref().is_some_and(|s| s.is_software_emulated),
            device: specs.map(|s| s.device_name),
            linux: cfg!(target_os = "linux"),
        }
    }

    pub(super) fn resolve(&self, saved: VideoRendering) -> (bool, Option<String>) {
        let mode = self.forced.unwrap_or(saved);
        if mode == Native {
            return (false, None);
        }
        if !self.linux {
            return (
                false,
                (mode == GpuTextures).then(|| "GPU textures currently require Linux".into()),
            );
        }
        let Some(device) = &self.device else {
            return (false, Some("the window has no GPU renderer".into()));
        };
        if self.software {
            return (
                false,
                Some(format!(
                    "software Vulkan device ({device}); GPU textures need a hardware GPU"
                )),
            );
        }
        // Expand Automatic only after playback and recovery checks on another adapter.
        let tested = device.contains("Intel") && device.contains("UHD Graphics 620");
        (mode == GpuTextures || tested, None)
    }
}

impl GpuTube {
    pub(super) fn change_renderer(&mut self, cx: &mut Context<Self>) {
        let (gpu, reason) = self.renderer_support.resolve(self.settings.video_rendering);
        if self.renderer_support.forced.is_some() {
            cx.notify();
            return;
        }
        if gpu == self.gpu_opt_in {
            if self.gpu_hdr_video.is_none() {
                self.gpu_fallback = reason;
            }
            cx.notify();
            return;
        }
        self.gpu_opt_in = gpu;
        self.gpu_fallback = reason;
        self.gpu_hdr_video = None;
        let local = self.casting.is_none() && !self.pip;
        let restart = local
            && (self.loading
                || self
                    .state
                    .as_ref()
                    .is_some_and(|s| s.playing && !s.idle && !s.ended));
        if local {
            self.player.stop();
        }
        if let Some(old) = self.embed.take() {
            let mut old = old.borrow_mut();
            old.set_visible(false);
            if let Some(cleanup) = old.cleanup() {
                self.gpu_cleanups.push(cleanup);
            }
        }
        if restart {
            // The source restart path preserves the current position and pause state.
            self.apply_player_settings_with_source(true, cx);
        } else {
            self.sync_embed();
            cx.notify();
        }
    }

    pub(super) fn renderer_status(&self) -> String {
        let mut parts = Vec::new();
        if let Some(mode) = self.renderer_support.forced {
            parts.push(format!(
                "GPUTUBE_GPU_VIDEO overrides this session ({})",
                mode.label()
            ));
        }
        let backend = if self.casting.is_some() {
            "Casting"
        } else if self.pip {
            "Picture in picture"
        } else if self.settings.audio_only {
            "Audio only"
        } else if let Some(embed) = &self.embed {
            if embed.borrow().draws_in_gpui() {
                GpuTextures.label()
            } else {
                Native.label()
            }
        } else if self.gpu_opt_in {
            "GPU textures on next video"
        } else {
            "Native mpv on next video"
        };
        parts.push(backend.to_owned());
        if self.casting.is_none()
            && !self.loading
            && !self.settings.audio_only
            && let Some(decoder) = self
                .state
                .as_ref()
                .filter(|s| s.playing)
                .and_then(|s| s.decoder.as_deref())
        {
            parts.push(if decoder == "no" {
                "Software decoding".into()
            } else {
                decoder.to_owned()
            });
        }
        if let Some(name) = &self.renderer_support.device {
            parts.push(name.clone());
        }
        if let Some(reason) = &self.gpu_fallback {
            parts.push(reason.clone());
        }
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_and_legacy_profiles_default_to_automatic_and_saved_choices_round_trip() {
        assert_eq!(Settings::default().video_rendering, Automatic);
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.video_rendering, Automatic);
        let unknown: Settings = serde_json::from_str(r#"{"video_rendering":"unknown"}"#).unwrap();
        assert_eq!(unknown.video_rendering, Native);
        for mode in VideoRendering::MODES {
            settings.video_rendering = mode;
            let json = serde_json::to_string(&settings).unwrap();
            assert_eq!(
                serde_json::from_str::<Settings>(&json)
                    .unwrap()
                    .video_rendering,
                mode
            );
        }
    }

    #[test]
    fn automatic_is_conservative_and_overrides_respect_platform_limits() {
        let mut support = RendererSupport {
            linux: true,
            software: false,
            device: Some("Intel(R) UHD Graphics 620 (KBL GT2)".into()),
            forced: None,
        };
        assert!(support.resolve(Automatic).0);
        assert!(!support.resolve(Native).0);
        support.device = Some("Other GPU".into());
        assert!(!support.resolve(Automatic).0);
        assert!(support.resolve(GpuTextures).0);
        support.forced = environment("OFF");
        assert!(!support.resolve(GpuTextures).0);
        support.forced = environment("1");
        assert!(support.resolve(Native).0);
        support.software = true;
        assert!(!support.resolve(Native).0);
        assert!(support.resolve(Native).1.is_some());
        support.software = false;
        support.linux = false;
        assert!(!support.resolve(GpuTextures).0);
        support.forced = None;
        assert_eq!(support.resolve(Automatic), (false, None));
        assert_eq!(environment("unknown"), None);
    }
}
