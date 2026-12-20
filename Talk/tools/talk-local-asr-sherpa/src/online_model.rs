//! Map validated online worker options to the native Sherpa recognizer.

use super::{
    optional_path_to_sherpa_string, path_to_sherpa_string, SherpaOnlineConfig,
    SherpaOnlineModelFamily,
};
use anyhow::{Context, Result};

impl SherpaOnlineConfig {
    pub(super) fn to_sherpa_recognizer_config(
        &self,
    ) -> Result<sherpa_onnx::OnlineRecognizerConfig> {
        let mut config = sherpa_onnx::OnlineRecognizerConfig::default();
        config.feat_config.sample_rate = self.sample_rate_hz as i32;
        config.model_config.tokens = Some(path_to_sherpa_string("--tokens", &self.tokens)?);
        config.model_config.num_threads = self.num_threads as i32;
        config.model_config.provider = Some(self.provider.clone());
        config.model_config.modeling_unit = self.modeling_unit.clone();
        config.model_config.bpe_vocab =
            optional_path_to_sherpa_string("--bpe-vocab", &self.bpe_vocab)?;
        config.decoding_method = Some(self.decoding_method.clone());
        config.enable_endpoint = self.enable_endpoint;
        config.rule1_min_trailing_silence = self.rule1_min_trailing_silence;
        config.rule2_min_trailing_silence = self.rule2_min_trailing_silence;
        config.rule3_min_utterance_length = self.rule3_min_utterance_length;
        config.max_active_paths = self.max_active_paths;
        config.hotwords_score = self.hotwords_score;
        config.blank_penalty = self.blank_penalty;
        config.hotwords_file =
            optional_path_to_sherpa_string("--hotwords-file", &self.hotwords_file)?;
        config.rule_fsts = optional_path_to_sherpa_string("--rule-fsts", &self.rule_fsts)?;
        config.rule_fars = optional_path_to_sherpa_string("--rule-fars", &self.rule_fars)?;

        match self.model_family {
            SherpaOnlineModelFamily::Transducer => {
                // Sherpa otherwise creates a separate encoder session to read metadata.
                // Never infer this from a display name, path or the family alone.
                config.model_config.model_type = self.model_type.clone();
                config.model_config.transducer.encoder =
                    Some(path_to_sherpa_string("--encoder", &self.encoder)?);
                config.model_config.transducer.decoder =
                    Some(path_to_sherpa_string("--decoder", &self.decoder)?);
                config.model_config.transducer.joiner = Some(path_to_sherpa_string(
                    "--joiner",
                    self.joiner
                        .as_ref()
                        .context("transducer sherpa config missing joiner")?,
                )?);
            }
            SherpaOnlineModelFamily::Paraformer => {
                config.model_config.paraformer.encoder =
                    Some(path_to_sherpa_string("--encoder", &self.encoder)?);
                config.model_config.paraformer.decoder =
                    Some(path_to_sherpa_string("--decoder", &self.decoder)?);
            }
            SherpaOnlineModelFamily::SenseVoice => {
                anyhow::bail!("sense-voice is not an online recognizer model")
            }
            SherpaOnlineModelFamily::Whisper => {
                anyhow::bail!("whisper is not an online recognizer model")
            }
        }

        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Cli, DaemonConfig};
    use clap::Parser;

    #[test]
    fn only_an_explicit_hint_skips_native_detection() {
        // Validate CLI -> recognizer options only; never load the marker as ONNX.
        let marker = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        for hint in [None, Some("zipformer2")] {
            let mut args = vec![
                "worker",
                "--mode",
                "sherpa-online",
                "--model",
                "zipformer-zh-en-punct-int8-480ms",
                "--tokens",
                marker,
                "--encoder",
                marker,
                "--decoder",
                marker,
                "--joiner",
                marker,
                "--online-tail-padding-ms",
                "0",
                "--enable-endpoint=false",
            ];
            if let Some(value) = hint {
                args.extend(["--online-model-type", value]);
            }
            let daemon = DaemonConfig::from_cli(Cli::try_parse_from(args).unwrap()).unwrap();
            let online = daemon.sherpa_online.unwrap();
            let native = online.to_sherpa_recognizer_config().unwrap();
            assert_eq!(native.model_config.model_type.as_deref(), hint);
            assert_eq!(native.model_config.num_threads, 2);
            assert_eq!(online.online_tail_padding_ms, 0);
            assert!(!native.enable_endpoint);
        }
    }

    #[test]
    fn unsupported_hints_and_modes_are_rejected_before_loading() {
        for value in ["", "zipformer", "ZIPFORMER2", "unknown"] {
            assert!(Cli::try_parse_from(["worker", "--online-model-type", value]).is_err());
        }
        for (mode, family) in [
            ("dry-run", "transducer"),
            ("sherpa-offline", "transducer"),
            ("sherpa-online", "paraformer"),
        ] {
            let cli = Cli::try_parse_from([
                "worker",
                "--mode",
                mode,
                "--model-family",
                family,
                "--online-model-type",
                "zipformer2",
            ])
            .unwrap();
            let err = DaemonConfig::from_cli(cli).unwrap_err();
            assert!(err.to_string().contains("--online-model-type requires"));
        }
    }
}
