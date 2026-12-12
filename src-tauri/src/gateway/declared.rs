//! The tools a request declares and how it asks for them to be used, read
//! from its metadata: what kind each tool is, never what it is told.
// Routing by the hosted tools a request needs reads these; until it does
// only the tests do.
#![cfg_attr(not(test), allow(dead_code))]
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeSet;

/// A tool its provider runs itself, by kind, whichever protocol declares it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HostedTool {
    /// `web_search` and its dated or suffixed versions
    /// (`web_search_preview`, Anthropic's `web_search_20250305`).
    WebSearch,
    /// xAI's search of X.
    XSearch,
    /// Gemini's `googleSearch`, and the `googleSearchRetrieval` before it.
    GoogleSearch,
    /// Anthropic's `web_fetch` and its dated versions.
    WebFetch,
    /// Gemini's `urlContext`.
    UrlContext,
    /// Anthropic's and Gemini's `code_execution`, OpenAI's and xAI's
    /// `code_interpreter`.
    CodeExecution,
    DeepseekWebSearch,
    DeepseekReadUrl,
    /// OpenAI's `image_generation`.
    ImageGeneration,
}
impl HostedTool {
    /// The hosted tool a declaration's type, or a Gemini declaration's key,
    /// names. Anything else is a tool of the client's own.
    pub fn of(kind: &str) -> Option<Self> {
        let dated = |name: &str| {
            kind == name
                || kind
                    .strip_prefix(name)
                    .is_some_and(|rest| rest.starts_with('_'))
        };
        Some(match kind {
            _ if dated("web_search") => Self::WebSearch,
            "x_search" => Self::XSearch,
            "googleSearch"
            | "google_search"
            | "googleSearchRetrieval"
            | "google_search_retrieval" => Self::GoogleSearch,
            _ if dated("web_fetch") => Self::WebFetch,
            "urlContext" | "url_context" => Self::UrlContext,
            "codeExecution" | "code_interpreter" => Self::CodeExecution,
            _ if dated("code_execution") => Self::CodeExecution,
            "deepseek_web_search" => Self::DeepseekWebSearch,
            "deepseek_read_url" => Self::DeepseekReadUrl,
            "image_generation" => Self::ImageGeneration,
            _ => return None,
        })
    }
}

/// How a request asks its tools to be used.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ToolChoice {
    /// As the model sees fit, or nothing said.
    #[default]
    Auto,
    None,
    /// Some tool must be called, whichever.
    Required,
    /// The tool by this name or type must be called: a function's name, or
    /// a hosted tool's type such as `web_search`.
    Named(String),
}

/// The tools a request declares, by kind, and how it asks them to be used.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeclaredTools {
    /// The hosted tools declared, each kind once.
    pub hosted: BTreeSet<HostedTool>,
    /// A tool of another kind is declared as well: a function, a custom
    /// tool or one the gateway does not know.
    pub other: bool,
    pub choice: ToolChoice,
}
impl DeclaredTools {
    /// Reads `tools` and `tool_choice` (Gemini: `toolConfig`) of a request,
    /// whether the value is the request itself or its projected metadata.
    pub fn of(request: &Value) -> Self {
        let mut declared = Self::default();
        for tool in request
            .get("tools")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let kinds: Vec<&str> = match tool.get("type") {
                Some(kind) => vec![kind.as_str().unwrap_or("")],
                None => tool
                    .as_object()
                    .map(|map| {
                        map.keys()
                            .map(String::as_str)
                            .filter(|key| super::metadata::gemini_tool(key))
                            .collect()
                    })
                    .unwrap_or_default(),
            };
            if kinds.is_empty() {
                declared.other = true;
            }
            for kind in kinds {
                match HostedTool::of(kind) {
                    Some(hosted) => {
                        declared.hosted.insert(hosted);
                    }
                    None => declared.other = true,
                }
            }
        }
        declared.choice = choice(request);
        declared
    }
    pub fn has(&self, tool: HostedTool) -> bool {
        self.hosted.contains(&tool)
    }
    /// The request declares tools, and every one is of a kind in `tools`.
    pub fn only(&self, tools: &[HostedTool]) -> bool {
        !self.other && !self.hosted.is_empty() && self.hosted.iter().all(|t| tools.contains(t))
    }
    /// The request asks that a tool be called: some tool, or one it names.
    pub fn forced(&self) -> bool {
        matches!(self.choice, ToolChoice::Required | ToolChoice::Named(_))
    }
    /// The request asks that the hosted `tool` be called: by name, or as
    /// any tool when it is the only kind declared.
    pub fn forces(&self, tool: HostedTool) -> bool {
        match &self.choice {
            ToolChoice::Named(name) => HostedTool::of(name) == Some(tool),
            ToolChoice::Required => self.only(&[tool]),
            _ => false,
        }
    }
}

/// `tool_choice` as each protocol words it: Responses and Chat Completions
/// `"required"` or an object naming the tool, Messages `{"type":"any"}` or
/// `{"type":"tool","name":…}`, Gemini `toolConfig.functionCallingConfig`.
fn choice(request: &Value) -> ToolChoice {
    let name = |value: &Value| {
        value
            .as_str()
            .filter(|name| !name.is_empty())
            .map(|name| ToolChoice::Named(name.into()))
    };
    if let Some(choice) = request.get("tool_choice") {
        return match choice {
            Value::String(mode) => mode_choice(mode),
            Value::Object(map) => match map.get("type").and_then(Value::as_str).unwrap_or("") {
                "auto" => ToolChoice::Auto,
                "none" => ToolChoice::None,
                "any" | "required" => ToolChoice::Required,
                "allowed_tools" => {
                    let mode = map
                        .get("mode")
                        .or_else(|| choice.pointer("/allowed_tools/mode"))
                        .and_then(Value::as_str)
                        .unwrap_or("auto");
                    mode_choice(mode)
                }
                "function" | "tool" | "custom" => name(&choice["name"])
                    .or_else(|| name(&choice["function"]["name"]))
                    .or_else(|| name(&choice["custom"]["name"]))
                    .unwrap_or(ToolChoice::Required),
                "mcp" => name(&choice["server_label"]).unwrap_or(ToolChoice::Required),
                "" => ToolChoice::Auto,
                // A hosted tool is named by its type.
                kind => ToolChoice::Named(kind.into()),
            },
            _ => ToolChoice::Auto,
        };
    }
    let config = request
        .get("toolConfig")
        .or_else(|| request.get("tool_config"));
    let Some(calling) = config.and_then(|c| {
        c.get("functionCallingConfig")
            .or_else(|| c.get("function_calling_config"))
    }) else {
        return ToolChoice::Auto;
    };
    match calling
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_uppercase()
        .as_str()
    {
        "ANY" => {
            let names = calling
                .get("allowedFunctionNames")
                .or_else(|| calling.get("allowed_function_names"))
                .and_then(Value::as_array);
            match names.map(Vec::as_slice) {
                Some([only]) => name(only).unwrap_or(ToolChoice::Required),
                _ => ToolChoice::Required,
            }
        }
        "NONE" => ToolChoice::None,
        _ => ToolChoice::Auto,
    }
}
fn mode_choice(mode: &str) -> ToolChoice {
    match mode {
        "required" | "any" => ToolChoice::Required,
        "none" => ToolChoice::None,
        _ => ToolChoice::Auto,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn projected(value: &Value) -> Value {
        let mut projector = super::super::metadata::Projector::default();
        let bytes = serde_json::to_vec(value).unwrap();
        // Split mid-token so the projection sees the request as it arrives.
        for part in bytes.chunks(7) {
            projector.feed(part);
        }
        projector.finish().expect("projected request")
    }

    /// Reads the request both whole and through its projected metadata, and
    /// requires both to agree.
    fn declared(request: Value) -> DeclaredTools {
        let whole = DeclaredTools::of(&request);
        let seen = DeclaredTools::of(&projected(&request));
        assert_eq!(whole, seen, "projection lost what the request declares");
        seen
    }

    #[test]
    fn hosted_tools_are_told_from_functions_in_every_protocol() {
        let responses = declared(json!({
            "model": "gpt-fixture",
            "tools": [
                {"type": "web_search", "filters": {"allowed_domains": ["example.invalid"]}},
                {"type": "web_search_preview_2025_03_11"},
                {"type": "image_generation", "quality": "low"},
                {"type": "code_interpreter", "container": {"type": "auto"}},
                {"type": "function", "name": "lookup", "parameters": {"type": "object"}}
            ],
            "tool_choice": "required"
        }));
        assert_eq!(
            responses.hosted,
            BTreeSet::from([
                HostedTool::WebSearch,
                HostedTool::ImageGeneration,
                HostedTool::CodeExecution
            ])
        );
        assert!(responses.other);
        assert_eq!(responses.choice, ToolChoice::Required);
        assert!(responses.forced());
        assert!(!responses.forces(HostedTool::WebSearch));

        let messages = declared(json!({
            "model": "claude-fixture",
            "tools": [
                {"type": "web_search_20250305", "name": "web_search", "max_uses": 3},
                {"type": "web_fetch_20250910", "name": "web_fetch"},
                {"type": "code_execution_20250825", "name": "code_execution"}
            ],
            "tool_choice": {"type": "tool", "name": "web_search"}
        }));
        assert_eq!(
            messages.hosted,
            BTreeSet::from([
                HostedTool::WebSearch,
                HostedTool::WebFetch,
                HostedTool::CodeExecution
            ])
        );
        assert!(!messages.other);
        assert_eq!(messages.choice, ToolChoice::Named("web_search".into()));
        assert!(messages.forces(HostedTool::WebSearch));

        let xai = declared(json!({
            "model": "grok-fixture",
            "tools": [{"type": "web_search"}, {"type": "x_search", "allowed_x_handles": ["fixture"]}],
            "tool_choice": {"type": "x_search"}
        }));
        assert!(xai.only(&[HostedTool::WebSearch, HostedTool::XSearch]));
        assert!(xai.forces(HostedTool::XSearch));

        let deepseek = declared(json!({
            "model": "deepseek-fixture",
            "tools": [
                {"type": "deepseek_web_search", "name": "deepseek_web_search"},
                {"type": "deepseek_read_url"}
            ]
        }));
        assert_eq!(
            deepseek.hosted,
            BTreeSet::from([HostedTool::DeepseekWebSearch, HostedTool::DeepseekReadUrl])
        );
        assert_eq!(deepseek.choice, ToolChoice::Auto);
        assert!(!deepseek.forced());
    }

    #[test]
    fn gemini_tools_are_named_by_their_keys() {
        let gemini = declared(json!({
            "contents": [{"role": "user", "parts": [{"text": "fixture"}]}],
            "tools": [
                {"googleSearch": {}},
                {"url_context": {}},
                {"codeExecution": {}},
                {"functionDeclarations": [{"name": "lookup", "description": "fixture"}]}
            ],
            "toolConfig": {"functionCallingConfig": {"mode": "ANY", "allowedFunctionNames": ["lookup"]}}
        }));
        assert_eq!(
            gemini.hosted,
            BTreeSet::from([
                HostedTool::GoogleSearch,
                HostedTool::UrlContext,
                HostedTool::CodeExecution
            ])
        );
        assert!(gemini.other);
        assert_eq!(gemini.choice, ToolChoice::Named("lookup".into()));

        let legacy = declared(json!({
            "tools": [{"google_search_retrieval": {"dynamic_retrieval_config": {"mode": "MODE_DYNAMIC"}}}],
            "tool_config": {"function_calling_config": {"mode": "any"}}
        }));
        assert!(legacy.only(&[HostedTool::GoogleSearch]));
        assert_eq!(legacy.choice, ToolChoice::Required);
        assert!(legacy.forces(HostedTool::GoogleSearch));
    }

    #[test]
    fn every_wording_of_a_tool_choice_is_read() {
        let cases = [
            (json!("auto"), ToolChoice::Auto),
            (json!("none"), ToolChoice::None),
            (json!("required"), ToolChoice::Required),
            (json!({"type": "any"}), ToolChoice::Required),
            (json!({"type": "none"}), ToolChoice::None),
            (
                json!({"type": "function", "name": "lookup"}),
                ToolChoice::Named("lookup".into()),
            ),
            (
                json!({"type": "function", "function": {"name": "lookup"}}),
                ToolChoice::Named("lookup".into()),
            ),
            (
                json!({"type": "allowed_tools", "mode": "required", "tools": [{"type": "web_search"}]}),
                ToolChoice::Required,
            ),
            (
                json!({"type": "allowed_tools", "allowed_tools": {"mode": "auto", "tools": []}}),
                ToolChoice::Auto,
            ),
            (
                json!({"type": "web_search_preview"}),
                ToolChoice::Named("web_search_preview".into()),
            ),
            (
                json!({"type": "image_generation"}),
                ToolChoice::Named("image_generation".into()),
            ),
        ];
        for (choice, expected) in cases {
            let request =
                json!({"tools": [{"type": "function", "name": "lookup"}], "tool_choice": choice});
            assert_eq!(declared(request).choice, expected, "{choice}");
        }
    }

    #[test]
    fn declarations_are_reduced_to_kinds_in_the_metadata() {
        let value = projected(&json!({
            "tools": [
                {"type": "function", "name": "secret_name", "description": "do not keep"},
                {"googleSearch": {"excludeDomains": ["example.invalid"]}}
            ],
            "tool_choice": {"type": "function", "name": "lookup"}
        }));
        assert_eq!(
            value["tools"],
            json!([{"type": "function"}, {"type": "googleSearch"}])
        );
        assert_eq!(
            value["tool_choice"],
            json!({"type": "function", "name": "lookup"})
        );
    }
}
