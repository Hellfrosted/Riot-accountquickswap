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
            "material" => (
                asset!("sfx/material-select.ogg"),
                asset!("sfx/material-confirm.ogg"),
            ),
            "fluent" => (
                asset!("sfx/fluent-select.ogg"),
                asset!("sfx/fluent-confirm.ogg"),
            ),
            "tokyo_night" => (
                asset!("sfx/tokyo-night-select.ogg"),
                asset!("sfx/tokyo-night-confirm.ogg"),
            ),
            "jetstream" => (
                asset!("sfx/jetstream-select.ogg"),
                asset!("sfx/jetstream-confirm.ogg"),
            ),
            "doki" => (
                asset!("sfx/doki-select.ogg"),
                asset!("sfx/doki-confirm.ogg"),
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

    const fn league_clip(self) -> (&'static [u8], f32) {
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
    // Decoded clips cached: a handful of sub-second clips, filled after interaction.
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
            if self.cache.len() < 32 && !samples.is_empty() && !samples.iter().all(|s| *s == 0.0) {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_theme_has_distinct_cues() -> Result<(), Box<dyn std::error::Error>> {
        let mut clips = std::collections::HashSet::new();
        for style in [
            "league_client",
            "valorant",
            "tft",
            "2xko",
            "material",
            "fluent",
            "tokyo_night",
            "jetstream",
            "doki",
        ] {
            for cue in [Cue::Click, Cue::Confirm] {
                let (clip, _) = cue.clip(style);
                let samples: Vec<_> = Decoder::new_vorbis(Cursor::new(clip))?
                    .map(f32::to_bits)
                    .collect();
                assert!(clips.insert(samples), "reused theme cue: {style}");
            }
        }
        Ok(())
    }

    #[test]
    fn embedded_cues_decode_as_vorbis() {
        for style in [
            "league_client",
            "valorant",
            "tft",
            "2xko",
            "material",
            "fluent",
            "tokyo_night",
            "jetstream",
            "doki",
        ] {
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
