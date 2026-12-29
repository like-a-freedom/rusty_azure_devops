use crate::domain::*;

pub(crate) fn normalize_description_fields(wf: &mut WorkItemFields) {
    if let Some(ref mut extra) = wf.extra
        && let Some(desc_val) = extra.get_mut("System.Description")
        && let Some(html) = desc_val.as_str()
    {
        *desc_val = serde_json::Value::String(html_to_markdown(html));
    }
    if let Some(ref mut desc) = wf.description {
        *desc = html_to_markdown(desc);
    }
}
