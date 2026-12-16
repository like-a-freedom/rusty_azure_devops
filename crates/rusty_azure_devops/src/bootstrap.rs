use azure_devops_client::AzureSdkClient;
use azure_devops_client::dashboard::{AzureDashboardClient, DashboardClientConfig};
use azure_devops_client::pull_request::{
    AzurePullRequestClient, PullRequestClient, PullRequestClientConfig, PullRequestLinks,
};
use std::sync::Arc;

use crate::{
    CommentOperations, DashboardOperations, LinkOperations, ProjectLookup, PullRequestOperations,
    QueryOperations, ServiceConfig, WorkItemOperations, config::Config,
};

/// Pre-built operation modules assembled from a shared client and config.
/// Constructed once at startup; handlers and the CLI receive them as a group.
pub struct Modules {
    pub work_items: WorkItemOperations,
    pub links: LinkOperations,
    pub comments: CommentOperations,
    pub projects: ProjectLookup,
    pub queries: QueryOperations,
    pub dashboards: DashboardOperations,
    pub pull_requests: PullRequestOperations,
    pub client: Arc<dyn azure_devops_client::AzureDevOpsClient>,
    pub service_config: ServiceConfig,
}

/// Build the shared `Modules` from a Config.
pub fn create_modules(config: &Config) -> Result<Modules, String> {
    let base = config
        .ado_base_url
        .clone()
        .ok_or_else(|| "ADO_BASE_URL required".to_string())?;
    let token = config.ado_token.clone();

    // The dashboard surface has its own adapter and its own REST profile. A
    // configuration it cannot use disables the dashboard operations only; work
    // items, comments and queries keep working.
    let dashboards = {
        let mut dashboard_config = DashboardClientConfig::new(base.clone(), token.clone());
        dashboard_config.organization = config.ado_organization.clone();
        dashboard_config.ca_cert = config.ado_ca_cert.clone();
        dashboard_config.api_version = config.ado_api_version.clone();
        match AzureDashboardClient::new(dashboard_config) {
            Ok(client) => DashboardOperations::new(Arc::new(client)),
            Err(error) => DashboardOperations::unavailable(error.into()),
        }
    };

    // Pull requests have their own bounded REST adapter. A profile it cannot
    // use disables this surface only; existing tools keep starting.
    let pull_requests = {
        let mut pr_config = PullRequestClientConfig::new(base.clone(), token.clone());
        pr_config.organization = config.ado_organization.clone();
        pr_config.ca_cert = config.ado_ca_cert.clone();
        pr_config.api_version = config.ado_api_version.clone();
        match AzurePullRequestClient::new(pr_config) {
            Ok(client) => {
                let client = Arc::new(client);
                let git: Arc<dyn PullRequestClient> = client.clone();
                let links: Arc<dyn PullRequestLinks> = client;
                PullRequestOperations::new(git, links)
            }
            Err(error) => PullRequestOperations::unavailable(error.into()),
        }
    };

    let mut builder = AzureSdkClient::builder(
        base.clone(),
        token,
        config.ado_organization.clone().unwrap_or_default(),
    );
    if let Some(ref ca_cert) = config.ado_ca_cert {
        builder = builder.ca_cert(ca_cert);
    }
    if let Some(ref p) = config.ado_default_project {
        builder = builder.project(p);
    }
    if let Some(ref v) = config.ado_api_version {
        builder = builder.api_version(v);
    }
    let client = Arc::new(builder.build().map_err(|error| error.to_string())?)
        as Arc<dyn azure_devops_client::AzureDevOpsClient>;

    let service_config = ServiceConfig {
        base_url: Some(base),
        default_project: config.ado_default_project.clone(),
        token_present: !config.ado_token.is_empty(),
    };

    Ok(Modules {
        work_items: WorkItemOperations::with_config(client.clone(), service_config.clone()),
        links: LinkOperations::with_config(client.clone(), service_config.clone()),
        comments: CommentOperations::new(client.clone()),
        projects: ProjectLookup::with_config(client.clone(), service_config.clone()),
        queries: QueryOperations::new(client.clone()),
        dashboards,
        pull_requests,
        client,
        service_config,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn modules_exposes_all_operations() {
        let config = Config {
            ado_token: "test-token".into(),
            ado_base_url: Some("https://tfs.example.com".into()),
            ado_organization: None,
            ado_api_version: Some("6.0".into()),
            ado_default_project: Some("Demo".into()),
            ado_ca_cert: None,
        };
        let modules = create_modules(&config).unwrap();
        assert_eq!(
            modules.service_config.default_project.as_deref(),
            Some("Demo")
        );
        assert!(modules.service_config.token_present);

        // Verify all modules are accessible via struct fields
        let _: WorkItemOperations = modules.work_items;
        let _: ProjectLookup = modules.projects;
        let _: QueryOperations = modules.queries;
        let _: LinkOperations = modules.links;
        let _: CommentOperations = modules.comments;
        assert!(
            modules.dashboards.api_version().is_some(),
            "a supported profile must yield a working dashboard client"
        );
    }

    #[test]
    fn an_unsupported_api_version_disables_only_the_dashboard_surface() {
        let config = Config {
            ado_token: "test-token".into(),
            ado_base_url: Some("https://tfs.example.com/tfs/DefaultCollection".into()),
            ado_organization: None,
            ado_api_version: Some("5.0".into()),
            ado_default_project: Some("Demo".into()),
            ado_ca_cert: None,
        };
        let modules = create_modules(&config).expect("work item modules still build");
        assert!(
            modules.dashboards.api_version().is_none(),
            "the dashboard surface reports the unsupported profile instead of breaking startup"
        );
    }

    #[test]
    fn create_modules_rejects_remote_http_endpoint() {
        let config = Config {
            ado_token: "synthetic-token".into(),
            ado_base_url: Some("http://tfs.example.invalid/tfs/DefaultCollection".into()),
            ado_organization: None,
            ado_api_version: None,
            ado_default_project: None,
            ado_ca_cert: None,
        };

        assert!(create_modules(&config).is_err());
    }

    #[test]
    fn create_modules_fails_without_base_url() {
        let config = Config {
            ado_token: "token".into(),
            ado_base_url: None,
            ado_organization: None,
            ado_api_version: None,
            ado_default_project: None,
            ado_ca_cert: None,
        };
        assert!(create_modules(&config).is_err());
    }
}
