use std::collections::HashSet;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::EngineError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybookId {
    Alternatives,
    VsComparison,
    BestOf,
    UseCase,
    Integrations,
    CostPricing,
    Glossary,
}

impl PlaybookId {
    pub const ALL: [PlaybookId; 7] = [
        PlaybookId::Alternatives,
        PlaybookId::VsComparison,
        PlaybookId::BestOf,
        PlaybookId::UseCase,
        PlaybookId::Integrations,
        PlaybookId::CostPricing,
        PlaybookId::Glossary,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Alternatives => "alternatives",
            Self::VsComparison => "vs_comparison",
            Self::BestOf => "best_of",
            Self::UseCase => "use_case",
            Self::Integrations => "integrations",
            Self::CostPricing => "cost_pricing",
            Self::Glossary => "glossary",
        }
    }
}

impl fmt::Display for PlaybookId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PlaybookId {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "alternatives" => Ok(Self::Alternatives),
            "vs_comparison" => Ok(Self::VsComparison),
            "best_of" => Ok(Self::BestOf),
            "use_case" => Ok(Self::UseCase),
            "integrations" => Ok(Self::Integrations),
            "cost_pricing" => Ok(Self::CostPricing),
            "glossary" => Ok(Self::Glossary),
            other => Err(EngineError::Validation(format!(
                "invalid playbook_id: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlaybookDef {
    pub id: PlaybookId,
    pub title: &'static str,
    pub description: &'static str,
    pub prompt_template: &'static str,
    pub personalize_with_competitors: bool,
}

const PLAYBOOKS: [PlaybookDef; 7] = [
    PlaybookDef {
        id: PlaybookId::Alternatives,
        title: "Alternatives",
        description: "Capture high-intent switchers searching for alternatives to leading competitors in your niche.",
        prompt_template: "Plan a cluster of alternatives blog posts for my business. Identify the competitors or leading brands in my niche whose alternatives people actually search for, then research keywords like '[competitor] alternatives', 'best [competitor] alternatives' and 'free [competitor] alternative' with live search volume and difficulty. If my business is local, ecommerce or content rather than software, adapt the pattern to fit it (for example substitutes, dupes, or 'like [brand]'). Show me the alternative-post keywords we can realistically rank for, ranked by opportunity, so I can pick which ones to schedule as articles.",
        personalize_with_competitors: true,
    },
    PlaybookDef {
        id: PlaybookId::VsComparison,
        title: "Vs / Comparison",
        description: "Rank for head-to-head brand vs competitor and competitor vs competitor buyer matchups.",
        prompt_template: "Plan a cluster of comparison blog posts for my business. Research '[my brand] vs [competitor]' keywords, plus high-value '[competitor] vs [competitor]' matchups in my niche where a neutral comparison article could rank, using live search volume and difficulty. Show me the strongest vs-post keywords ranked by how realistic they are for us to win, so I can pick which ones to schedule as articles.",
        personalize_with_competitors: true,
    },
    PlaybookDef {
        id: PlaybookId::BestOf,
        title: "Best-of Listicles",
        description: "Target 'best [category]' and 'best [category] for [audience]' roundup keywords.",
        prompt_template: "Plan a cluster of best-of listicle blog posts for my niche. Research 'best [category]', 'best [category] for [audience]' and 'top [category]' keywords where a roundup article featuring my business could rank, using live search volume and difficulty. Match [category] to what my business actually offers (a product, service, tool, place or resource). Prioritize long-tail variations with realistic difficulty and show me the strongest listicle keywords so I can pick which ones to schedule as articles.",
        personalize_with_competitors: false,
    },
    PlaybookDef {
        id: PlaybookId::UseCase,
        title: "Use-case / Persona",
        description: "Match your product offering to specific buyer personas, industries, and jobs-to-be-done.",
        prompt_template: "Plan a cluster of use-case and persona blog posts for my business. Break my audience into its main personas, industries and jobs-to-be-done, then research '[what I offer] for [persona or industry]' and '[use case] for [persona]' keywords with live search volume and difficulty. Show me the strongest use-case keywords grouped by persona so I can pick which ones to schedule as articles.",
        personalize_with_competitors: false,
    },
    PlaybookDef {
        id: PlaybookId::Integrations,
        title: "Integrations",
        description: "Target workflows connecting your product with adjacent tools in your customer stack.",
        prompt_template: "Plan a cluster of integration blog posts for my product. List the tools and platforms my customers most likely use alongside my product, then research '[my product] [tool] integration', 'connect [tool] to [product category]' and '[tool] [category] integration' keywords with live search volume and difficulty. Show me the integration keywords with real demand and realistic difficulty so I can pick which ones to schedule as articles.",
        personalize_with_competitors: false,
    },
    PlaybookDef {
        id: PlaybookId::CostPricing,
        title: "Cost & Pricing",
        description: "Capture bottom-of-funnel buyers researching category and competitor pricing before purchase.",
        prompt_template: "Plan a cluster of cost and pricing blog posts for my business. Research high-intent keywords like 'how much does [product or service] cost', '[category] pricing', 'average cost of [service]' and '[competitor] pricing' with live search volume and difficulty. These capture buyers comparing price and budget right before they decide. Match the phrasing to what my business sells. Show me the strongest cost and pricing keywords so I can pick which ones to schedule as articles.",
        personalize_with_competitors: false,
    },
    PlaybookDef {
        id: PlaybookId::Glossary,
        title: "Glossary / What is",
        description: "Build topical authority around low-competition definitional terms and core domain concepts.",
        prompt_template: "Plan a cluster of glossary blog posts for my niche. Collect the core terms, concepts and acronyms my audience needs explained, then research 'what is [term]', '[term] meaning' and '[term] definition' keywords with live search volume and difficulty. Prioritize definitional terms relevant to my business with low competition, and show me the strongest glossary keywords so I can pick which ones to schedule as articles.",
        personalize_with_competitors: false,
    },
];

pub fn all_playbooks() -> &'static [PlaybookDef] {
    &PLAYBOOKS
}

pub fn get_playbook(id: PlaybookId) -> &'static PlaybookDef {
    PLAYBOOKS
        .iter()
        .find(|def| def.id == id)
        .expect("all PlaybookId variants exist in PLAYBOOKS")
}

pub fn render_playbook_prompt(id: PlaybookId, competitors: &[String]) -> String {
    let def = get_playbook(id);
    if !def.personalize_with_competitors {
        return def.prompt_template.to_string();
    }

    let mut seen = HashSet::new();
    let mut top_competitors = Vec::new();
    for raw in competitors {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_lowercase()) {
            top_competitors.push(trimmed.to_string());
            if top_competitors.len() >= 8 {
                break;
            }
        }
    }

    if top_competitors.is_empty() {
        def.prompt_template.to_string()
    } else {
        format!(
            "{}\n\nPrioritize our configured competitors first: {}.",
            def.prompt_template,
            top_competitors.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERBATIM_ALTERNATIVES: &str = "Plan a cluster of alternatives blog posts for my business. Identify the competitors or leading brands in my niche whose alternatives people actually search for, then research keywords like '[competitor] alternatives', 'best [competitor] alternatives' and 'free [competitor] alternative' with live search volume and difficulty. If my business is local, ecommerce or content rather than software, adapt the pattern to fit it (for example substitutes, dupes, or 'like [brand]'). Show me the alternative-post keywords we can realistically rank for, ranked by opportunity, so I can pick which ones to schedule as articles.";

    const VERBATIM_VS_COMPARISON: &str = "Plan a cluster of comparison blog posts for my business. Research '[my brand] vs [competitor]' keywords, plus high-value '[competitor] vs [competitor]' matchups in my niche where a neutral comparison article could rank, using live search volume and difficulty. Show me the strongest vs-post keywords ranked by how realistic they are for us to win, so I can pick which ones to schedule as articles.";

    const VERBATIM_BEST_OF: &str = "Plan a cluster of best-of listicle blog posts for my niche. Research 'best [category]', 'best [category] for [audience]' and 'top [category]' keywords where a roundup article featuring my business could rank, using live search volume and difficulty. Match [category] to what my business actually offers (a product, service, tool, place or resource). Prioritize long-tail variations with realistic difficulty and show me the strongest listicle keywords so I can pick which ones to schedule as articles.";

    const VERBATIM_USE_CASE: &str = "Plan a cluster of use-case and persona blog posts for my business. Break my audience into its main personas, industries and jobs-to-be-done, then research '[what I offer] for [persona or industry]' and '[use case] for [persona]' keywords with live search volume and difficulty. Show me the strongest use-case keywords grouped by persona so I can pick which ones to schedule as articles.";

    const VERBATIM_INTEGRATIONS: &str = "Plan a cluster of integration blog posts for my product. List the tools and platforms my customers most likely use alongside my product, then research '[my product] [tool] integration', 'connect [tool] to [product category]' and '[tool] [category] integration' keywords with live search volume and difficulty. Show me the integration keywords with real demand and realistic difficulty so I can pick which ones to schedule as articles.";

    const VERBATIM_COST_PRICING: &str = "Plan a cluster of cost and pricing blog posts for my business. Research high-intent keywords like 'how much does [product or service] cost', '[category] pricing', 'average cost of [service]' and '[competitor] pricing' with live search volume and difficulty. These capture buyers comparing price and budget right before they decide. Match the phrasing to what my business sells. Show me the strongest cost and pricing keywords so I can pick which ones to schedule as articles.";

    const VERBATIM_GLOSSARY: &str = "Plan a cluster of glossary blog posts for my niche. Collect the core terms, concepts and acronyms my audience needs explained, then research 'what is [term]', '[term] meaning' and '[term] definition' keywords with live search volume and difficulty. Prioritize definitional terms relevant to my business with low competition, and show me the strongest glossary keywords so I can pick which ones to schedule as articles.";

    #[test]
    fn playbooks_match_all_seven_recovered_templates_and_inject_competitors() {
        let all = all_playbooks();
        assert_eq!(all.len(), 7);

        let expected = [
            (
                PlaybookId::Alternatives,
                "Alternatives",
                true,
                VERBATIM_ALTERNATIVES,
            ),
            (
                PlaybookId::VsComparison,
                "Vs / Comparison",
                true,
                VERBATIM_VS_COMPARISON,
            ),
            (
                PlaybookId::BestOf,
                "Best-of Listicles",
                false,
                VERBATIM_BEST_OF,
            ),
            (
                PlaybookId::UseCase,
                "Use-case / Persona",
                false,
                VERBATIM_USE_CASE,
            ),
            (
                PlaybookId::Integrations,
                "Integrations",
                false,
                VERBATIM_INTEGRATIONS,
            ),
            (
                PlaybookId::CostPricing,
                "Cost & Pricing",
                false,
                VERBATIM_COST_PRICING,
            ),
            (
                PlaybookId::Glossary,
                "Glossary / What is",
                false,
                VERBATIM_GLOSSARY,
            ),
        ];

        let competitors = vec!["Apollo.io".to_string(), "Hunter.io".to_string()];

        for (idx, (id, title, personalize, verbatim)) in expected.into_iter().enumerate() {
            assert_eq!(all[idx].id, id);
            assert_eq!(all[idx].title, title);
            assert_eq!(all[idx].personalize_with_competitors, personalize);
            assert_eq!(all[idx].prompt_template, verbatim);
            assert_eq!(PlaybookId::from_str(id.as_str()).unwrap(), id);

            // Empty competitors returns exact verbatim template
            assert_eq!(render_playbook_prompt(id, &[]), verbatim);

            // Configured competitors are injected iff personalize_with_competitors == true
            let rendered = render_playbook_prompt(id, &competitors);
            assert!(rendered.contains(verbatim));
            if personalize {
                assert!(
                    rendered.contains("Apollo.io, Hunter.io"),
                    "expected competitors injected for {id}, got: {rendered}"
                );
            } else {
                assert_eq!(
                    rendered, verbatim,
                    "expected non-personalized playbook {id} to match verbatim template"
                );
            }
        }
    }
}
