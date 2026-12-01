use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum OrbState {
    /// Matte obsidian + subtle steel-amber breathing ring (standby for "Hey Zero").
    Idle = 0,
    /// Electric DeLorean cyan sonar rings pulsing with your live voice.
    Listening = 1,
    /// Bat-amber / gold spinning flux core (local GTX 1650 Qwen2.5-1.5B).
    ThinkingLocal = 2,
    /// Neon violet flux surge (escalated to Claude or Gemini).
    ThinkingCloud = 3,
    /// Tactical crimson pulse (Tier-2 safety gate waiting for "Yes" / "Cancel").
    AwaitingConfirm = 4,
    /// Bright silver-cyan Prime Commander wave dancing to Zero's speech output.
    Speaking = 5,
    /// Dim slate ring (mic muted via system tray).
    Muted = 6,
}

impl OrbState {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Listening,
            2 => Self::ThinkingLocal,
            3 => Self::ThinkingCloud,
            4 => Self::AwaitingConfirm,
            5 => Self::Speaking,
            6 => Self::Muted,
            _ => Self::Idle,
        }
    }

    /// Primary and accent RGB palette for each state (Stealth + Back-to-the-Future Flux).
    pub fn palette(self) -> ([f32; 3], [f32; 3]) {
        match self {
            // Obsidian core + subtle warm steel-amber rim
            OrbState::Idle => ([0.22, 0.34, 0.46], [0.78, 0.56, 0.22]),
            // Electric DeLorean cyan + bright ice white
            OrbState::Listening => ([0.08, 0.86, 1.00], [0.55, 0.96, 1.00]),
            // Bat-amber + molten gold
            OrbState::ThinkingLocal => ([1.00, 0.64, 0.08], [1.00, 0.88, 0.35]),
            // Neon violet + electric magenta-blue
            OrbState::ThinkingCloud => ([0.62, 0.24, 1.00], [0.22, 0.72, 1.00]),
            // Tactical crimson + hot coral alert
            OrbState::AwaitingConfirm => ([1.00, 0.16, 0.22], [1.00, 0.52, 0.20]),
            // Prime Commander silver-blue + cyan pulse
            OrbState::Speaking => ([0.18, 0.76, 1.00], [0.85, 0.95, 1.00]),
            // Dim dark slate
            OrbState::Muted => ([0.26, 0.28, 0.32], [0.45, 0.22, 0.24]),
        }
    }
}

/// Lock-free atomic state bridge shared between the voice engine, system tray, and 60 FPS GPU orb.
#[derive(Clone)]
pub struct HudHandle {
    state: Arc<AtomicU8>,
    audio_level: Arc<AtomicU32>,
    muted: Arc<AtomicBool>,
    visible: Arc<AtomicBool>,
    draggable: Arc<AtomicBool>,
    monitor_epoch: Arc<AtomicU32>,
    should_quit: Arc<AtomicBool>,
}

impl Default for HudHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl HudHandle {
    pub fn new() -> Self {
        Self {
            state: Arc::new(AtomicU8::new(OrbState::Idle as u8)),
            audio_level: Arc::new(AtomicU32::new(0.0f32.to_bits())),
            muted: Arc::new(AtomicBool::new(false)),
            visible: Arc::new(AtomicBool::new(true)),
            draggable: Arc::new(AtomicBool::new(false)),
            monitor_epoch: Arc::new(AtomicU32::new(0)),
            should_quit: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn set_state(&self, s: OrbState) {
        self.state.store(s as u8, Ordering::Relaxed);
    }

    pub fn state(&self) -> OrbState {
        if self.is_muted() {
            return OrbState::Muted;
        }
        OrbState::from_u8(self.state.load(Ordering::Relaxed))
    }

    /// Sets normalized audio amplitude in `0.0..=1.0` (used to drive live GPU orb ripples).
    pub fn set_audio_level(&self, level: f32) {
        let clamped = level.clamp(0.0, 1.0);
        self.audio_level.store(clamped.to_bits(), Ordering::Relaxed);
    }

    pub fn audio_level(&self) -> f32 {
        f32::from_bits(self.audio_level.load(Ordering::Relaxed))
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::SeqCst);
    }

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::SeqCst)
    }

    pub fn toggle_muted(&self) -> bool {
        let prev = self.muted.fetch_xor(true, Ordering::SeqCst);
        !prev
    }

    pub fn set_visible(&self, visible: bool) {
        self.visible.store(visible, Ordering::SeqCst);
    }

    pub fn is_visible(&self) -> bool {
        self.visible.load(Ordering::SeqCst)
    }

    pub fn toggle_visible(&self) -> bool {
        let prev = self.visible.fetch_xor(true, Ordering::SeqCst);
        !prev
    }

    pub fn is_draggable(&self) -> bool {
        self.draggable.load(Ordering::SeqCst)
    }

    pub fn toggle_draggable(&self) -> bool {
        let prev = self.draggable.fetch_xor(true, Ordering::SeqCst);
        !prev
    }

    /// Signals the floating GPU Orb to teleport to the next extended monitor.
    pub fn request_next_monitor(&self) {
        self.monitor_epoch.fetch_add(1, Ordering::SeqCst);
    }

    pub fn monitor_epoch(&self) -> u32 {
        self.monitor_epoch.load(Ordering::SeqCst)
    }

    pub fn request_quit(&self) {
        self.should_quit.store(true, Ordering::SeqCst);
    }

    pub fn should_quit(&self) -> bool {
        self.should_quit.load(Ordering::SeqCst)
    }
}
