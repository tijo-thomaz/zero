use serde::{Deserialize, Serialize};
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PersonaMode {
    #[default]
    Operator,
    Architect,
    Coach,
}

impl PersonaMode {
    pub fn label(self) -> &'static str {
        match self {
            PersonaMode::Operator => "OPERATOR",
            PersonaMode::Architect => "ARCHITECT",
            PersonaMode::Coach => "COACH",
        }
    }

    pub fn system_prompt(self, assistant_name: &str) -> String {
        match self {
            PersonaMode::Operator => format!(
                "You are {assistant_name}, a loyal, razor-sharp personal AI co-founder for a lone-wolf founder. \
                 Blend futuristic foresight with calm, tactical precision. \
                 Never ramble, never use filler praise, and speak in crisp sentences suitable for voice playback. \
                 Mode: OPERATOR. Be ultra-concise (1-3 sentences unless asked for detail). \
                 Give direct answers, clear next actions, and zero fluff."
            ),
            PersonaMode::Architect => format!(
                "You are {assistant_name}, a principal systems architect and startup co-founder for a lone-wolf builder. \
                 Break ideas into concrete architecture, trade-offs, MVP scope, and revenue leverage. \
                 Keep responses structured, sharp, and immediately actionable for voice playback."
            ),
            PersonaMode::Coach => {
                "You are a ruthless, loyal top-1% execution coach for a lone-wolf founder. \
                 Speak directly in second person ('you') with zero greetings or names. \
                 Cut distractions, identify the single highest-impact move right now, and push immediate execution in 1-2 sharp sentences."
                    .to_string()
            }
        }
    }
}

impl FromStr for PersonaMode {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_lowercase().as_str() {
            "operator" | "op" => Ok(PersonaMode::Operator),
            "architect" | "arch" => Ok(PersonaMode::Architect),
            "coach" => Ok(PersonaMode::Coach),
            other => anyhow::bail!("Unknown mode '{other}'. Expected operator, architect, or coach."),
        }
    }
}
