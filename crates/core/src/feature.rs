use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::string_enum;

string_enum! {
    pub enum FeatureMaturity {
        Missing => "missing",
        Planned => "planned",
        InProgress => "in_progress",
        Partial => "partial",
        Experimental => "experimental",
        ImplementedInSource => "implemented_in_source",
        Integrated => "integrated",
        Functional => "functional",
        Verified => "verified",
        NeedsImprovement => "needs_improvement",
        NeedsPolish => "needs_polish",
        Broken => "broken",
        ProductionReady => "production_ready",
        Deprecated => "deprecated",
    }
}

string_enum! {
    pub enum EvidenceKind {
        Documentation => "documentation",
        Source => "source",
        Accessible => "accessible",
        Manual => "manual",
        Verification => "verification",
        AgentClaim => "agent_claim",
    }
}

impl FeatureMaturity {
    pub fn requires_verification_evidence(self) -> bool {
        matches!(
            self,
            FeatureMaturity::Verified | FeatureMaturity::ProductionReady
        )
    }

    pub fn is_done(self) -> bool {
        matches!(
            self,
            FeatureMaturity::Verified
                | FeatureMaturity::ProductionReady
                | FeatureMaturity::Functional
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feature {
    pub id: i64,
    pub project_id: i64,
    pub key: String,
    pub title: String,
    pub description: Option<String>,
    pub maturity: FeatureMaturity,
    pub milestone_id: Option<i64>,
    pub source_ref: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureEvidence {
    pub id: i64,
    pub feature_id: i64,
    pub maturity: FeatureMaturity,
    pub kind: EvidenceKind,
    pub detail: String,
    pub verification_id: Option<i64>,
    pub created_at: DateTime<Utc>,
}
