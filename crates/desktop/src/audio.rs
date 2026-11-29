use crate::assets::asset;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player};
use std::{
    io::Cursor,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub enum Cue {
    Click,
    Hover,
    PlayHover,
    Navigation,
    Toggle,
    Cancel,
    Confirm,
    Error,
}

impl Cue {
    fn clip(self) -> (&'static [u8], f32) {
        match self {
            Self::Click => (asset!("sfx/lol_click_gold.ogg"), -8.0),
            Self::Hover => (asset!("sfx/lol_hover_generic.ogg"), -12.0),
            Self::PlayHover => (asset!("sfx/lol_hover_gold.ogg"), -10.0),
            Self::Navigation => (asset!("sfx/lol_nav_tab.ogg"), -8.0),
            Self::Toggle => (asset!("sfx/lol_toggle_checkbox.ogg"), -8.0),
            Self::Cancel => (asset!("sfx/lol_cancel_close.ogg"), -9.0),
            Self::Confirm => (asset!("sfx/lol_confirm_play.ogg"), -7.0),
            Self::Error => (asset!("sfx/lol_error_noclick.ogg"), -9.0),
        }
    }
}

#[derive(Default)]
pub struct Audio {
    output: Option<MixerDeviceSink>,
    last_hover: Option<Instant>,
}

impl Audio {
    pub fn play(&mut self, cue: Cue) {
        if matches!(cue, Cue::Hover | Cue::PlayHover) {
            let now = Instant::now();
            if self
                .last_hover
                .is_some_and(|last| now - last < Duration::from_millis(35))
            {
                return;
            }
            self.last_hover = Some(now);
        }
        if self.output.is_none() {
            self.output = DeviceSinkBuilder::open_default_sink()
                .ok()
                .map(|mut output| {
                    output.log_on_drop(false);
                    output
                });
        }
        let Some(output) = &self.output else { return };
        let (bytes, db) = cue.clip();
        if let Ok(source) = Decoder::new_vorbis(Cursor::new(bytes)) {
            let player = Player::connect_new(output.mixer());
            player.set_volume(10.0_f32.powf(db / 20.0));
            player.append(source);
            player.detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_cues_decode_as_vorbis() {
        for cue in [
            Cue::Click,
            Cue::Hover,
            Cue::PlayHover,
            Cue::Navigation,
            Cue::Toggle,
            Cue::Cancel,
            Cue::Confirm,
            Cue::Error,
        ] {
            let (clip, _) = cue.clip();
            assert!(
                Decoder::new_vorbis(Cursor::new(clip))
                    .unwrap()
                    .any(|sample| sample != 0.0)
            );
        }
    }
}
