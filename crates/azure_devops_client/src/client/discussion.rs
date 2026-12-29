//! Read a complete discussion before callers use it to reconcile a write.
use super::{AzureError, AzureErrorExt, AzureSdkClient, COMMENTS_API_VERSION, Comment, HttpError};
use serde::Deserialize;
use std::collections::HashSet;

const PAGE_LIMIT: usize = 100;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    comments: Vec<Entry>,
    count: Option<usize>,
    total_count: Option<usize>,
    continuation_token: Option<String>,
    next_page: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    id: Option<i64>,
    text: String,
    created_by: Option<Identity>,
    created_date: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Identity {
    display_name: Option<String>,
}

fn incomplete() -> AzureError {
    AzureError::Http(HttpError::decode(
        "Cannot verify the complete discussion. Check Azure DevOps before posting another comment.",
    ))
}

impl AzureSdkClient {
    async fn comment_page(
        &self,
        id: i32,
        project: &str,
        token: Option<&str>,
    ) -> Result<Page, AzureError> {
        if self.base_contains_collection {
            let mut path = format!("{project}/_apis/wit/workItems/{id}/comments");
            if let Some(token) = token {
                path.push('?');
                path.push_str(
                    &url::form_urlencoded::Serializer::new(String::new())
                        .append_pair("continuationToken", token)
                        .finish(),
                );
            }
            let value = self
                .fallback
                .as_ref()
                .ok_or_else(|| AzureError::Config("missing on-prem fallback".into()))?
                .get_with_api_version(&path, COMMENTS_API_VERSION)
                .await?;
            return serde_json::from_value(value).map_err(|_| incomplete());
        }
        let response = self
            .retry
            .retry_policy()
            .retry_async(|| async {
                let mut req = self.wit_client.comments_client().get_comments(
                    self.effective_org(),
                    project.to_owned(),
                    id,
                );
                if let Some(token) = token {
                    req = req.continuation_token(token);
                }
                req.send().await.map_err(AzureErrorExt::into_azure)
            })
            .await?;
        // The generated model silently substitutes [] for a missing comments array.
        response
            .into_raw_response()
            .into_body()
            .json()
            .map_err(|_| incomplete())
    }

    pub(super) async fn comments_in_project(
        &self,
        id: i32,
        project: String,
    ) -> Result<Vec<Comment>, AzureError> {
        let mut comments = Vec::new();
        let mut tokens = HashSet::new();
        let mut ids = HashSet::new();
        let mut token = None;
        let mut total = None;
        for _ in 0..PAGE_LIMIT {
            let page = self.comment_page(id, &project, token.as_deref()).await?;
            if page.count.is_some_and(|count| count != page.comments.len())
                || page
                    .total_count
                    .is_some_and(|count| total.is_some_and(|known| known != count))
            {
                return Err(incomplete());
            }
            total = total.or(page.total_count);
            for item in page.comments {
                if item.id.is_some_and(|id| !ids.insert(id)) {
                    return Err(incomplete());
                }
                comments.push(Comment {
                    id: item.id,
                    author: item.created_by.and_then(|a| a.display_name),
                    text: item.text,
                    created_at: item.created_date,
                });
            }
            token = page.continuation_token.filter(|s| !s.is_empty());
            match &token {
                Some(t) if !tokens.insert(t.clone()) => return Err(incomplete()),
                Some(_) => continue,
                None if page.next_page.is_some_and(|url| !url.is_empty())
                    || total.is_some_and(|n| n != comments.len()) =>
                {
                    return Err(incomplete());
                }
                None => return Ok(comments),
            }
        }
        Err(incomplete())
    }
}
