pub mod client;
pub mod improvements;

pub use client::{
    DEFAULT_GOOGLE_TOKEN_URL, DEFAULT_GSC_API_BASE_URL, GSC_READONLY_SCOPE, GscClient,
    GscQueryMetric, OauthCredentials, ServiceAccountCredentials,
};
pub use improvements::{
    CandidateDetection, ImprovementService, ImprovementStatus, OpportunityType, RewriteBrief,
    detect_improvement_candidates,
};
