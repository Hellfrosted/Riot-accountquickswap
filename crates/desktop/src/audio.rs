use crate::assets::asset;
use rodio::{
    ChannelCount, Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, SampleRate, Source,
    buffer::SamplesBuffer,
};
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
    fn clip(self, style: &str) -> (&'static [u8], f32) {
        let (select, confirm): (&[u8], &[u8]) = match style {
            "valorant" => (
                asset!("sfx/valorant-select.ogg"),
                asset!("sfx/valorant-confirm.ogg"),
            ),
            "tft" => (asset!("sfx/tft-select.ogg"), asset!("sfx/tft-confirm.ogg")),
            "2xko" => (
                asset!("sfx/2xko-select.ogg"),
                asset!("sfx/2xko-confirm.ogg"),
            ),
            _ => return self.league_clip(),
        };
        match self {
            Self::Hover | Self::PlayHover => (select, -18.0),
            Self::Click | Self::Toggle | Self::Cancel => (select, -9.0),
            Self::Confirm | Self::Navigation => (confirm, -9.0),
            Self::Error => self.league_clip(),
        }
    }

    fn league_clip(self) -> (&'static [u8], f32) {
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
    // Decoded samples keyed by clip pointer. Hover/click cues repeat constantly;
    // decoding Vorbis on the UI thread per play was the felt hitch. Bounded:
    // a handful of sub-second clips, filled only after the user interacts.
    cache: Vec<(usize, ChannelCount, SampleRate, Vec<f32>)>,
}

impl Audio {
    pub fn play(&mut self, cue: Cue, style: &str) {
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
        self.ensure_sink();
        let Some(output) = &self.output else { return };
        let (bytes, db) = cue.clip(style);
        let key = bytes.as_ptr() as usize;
        let source = if let Some((_, channels, rate, samples)) =
            self.cache.iter().find(|(clip, ..)| *clip == key)
        {
            SamplesBuffer::new(*channels, *rate, samples.clone())
        } else if let Ok(decoder) = Decoder::new_vorbis(Cursor::new(bytes)) {
            let (channels, rate) = (decoder.channels(), decoder.sample_rate());
            let samples: Vec<f32> = decoder.collect();
            if self.cache.len() < 16 && !samples.is_empty() && !samples.iter().all(|s| *s == 0.0) {
                self.cache.push((key, channels, rate, samples.clone()));
            }
            SamplesBuffer::new(channels, rate, samples)
        } else {
            return;
        };
        let player = Player::connect_new(output.mixer());
        player.set_volume(10.0_f32.powf(db / 20.0));
        player.append(source);
        player.detach();
    }

    fn ensure_sink(&mut self) {
        if self.output.is_none() {
            self.output = DeviceSinkBuilder::open_default_sink()
                .ok()
                .map(|mut output| {
                    output.log_on_drop(false);
                    output
                });
        }
    }

    /// Opens the output device ahead of the first cue so the first hover or
    /// click does not pay device startup on the interaction path.
    pub fn prewarm(&mut self) {
        self.ensure_sink();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_themes_have_distinct_cues() -> Result<(), Box<dyn std::error::Error>> {
        let mut clips = std::collections::HashSet::new();
        for style in ["league_client", "valorant", "tft", "2xko"] {
            for cue in [Cue::Click, Cue::Confirm] {
                let (clip, _) = cue.clip(style);
                let samples: Vec<_> = Decoder::new_vorbis(Cursor::new(clip))?
                    .map(f32::to_bits)
                    .collect();
                assert!(clips.insert(samples), "reused game cue: {style}");
            }
        }
        Ok(())
    }

    #[test]
    fn embedded_cues_decode_as_vorbis() {
        for style in ["league_client", "valorant", "tft", "2xko", "clean", "fancy"] {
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
                let (clip, _) = cue.clip(style);
                assert!(
                    Decoder::new_vorbis(Cursor::new(clip))
                        .unwrap()
                        .any(|sample| sample != 0.0),
                    "silent {style} cue"
                );
            }
        }
    }
}
