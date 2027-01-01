use super::*;
use crate::acp::requests::{cancelled, Offer};
use crate::acp::tools::text_part;

const AGENT: &str = "sub agent · ";
const FOLDER: &str = "Working directory\n";
const ASKS: &str = "Requesting approval to ";
const REVIEWED: &str = "\n\nRequesting approval to ";
const PLAN: &str = "Plan saved to: ";
const PARAMS: usize = 1 << 20;

fn options(params: &Value) -> Option<Vec<ApprovalOption>> {
    let mut choices: Vec<ApprovalOption> = vec![];
    for option in params["options"].as_array()?.iter().take(16) {
        let kind = match field(option, "kind") {
            "allow_once" => ApprovalChoice::AllowOnce,
            "allow_always" => ApprovalChoice::AllowSession,
            "reject_once" => ApprovalChoice::Deny,
            "reject_always" => ApprovalChoice::DenyAlways,
            _ => continue,
        };
        let id = field(option, "optionId");
        let name = field(option, "name");
        if id.is_empty() || id.len() > 512 || name.len() > 1024 || choices.iter().any(|choice| choice.id == id) {
            return None;
        }
        choices.push(ApprovalOption { id: id.to_owned(), kind, detail: (!name.trim().is_empty()).then(|| name.to_owned()) });
    }
    choices.iter().any(|choice| matches!(choice.kind, ApprovalChoice::Deny | ApprovalChoice::DenyAlways)).then_some(choices)
}

fn runs(name: &str, tool: &Value) -> bool {
    name == "Bash" || field(tool, "kind") == "execute"
}

struct Card<'a> {
    name: &'a str,
    agent: Option<&'a str>,
    folder: Option<&'a str>,
    review: Option<&'a str>,
    body: Vec<&'a str>,
}

impl<'a> Card<'a> {
    fn new(tool: &'a Value) -> Self {
        let name = field(tool, "title");
        let mut body: Vec<&str> = items(&tool["content"]).iter().filter_map(text_part).collect();
        let (mut agent, mut folder, mut review) = (None, None, None);
        if let Some(text) = body.pop_if(|text| text.starts_with(ASKS) || text.contains(REVIEWED)) {
            review = text.split_once(REVIEWED).map(|(review, _)| review.trim()).filter(|review| !review.is_empty());
        }
        if matches!(tools::origin(field(tool, "toolCallId")), tools::Origin::Agent) {
            agent = body.pop_if(|text| text.starts_with(AGENT)).and_then(|text| text.strip_prefix(AGENT));
        }
        if runs(name, tool) && body.len() > 1 {
            folder = body.pop_if(|text| text.starts_with(FOLDER)).and_then(|text| text.strip_prefix(FOLDER));
        }
        Self { name, agent, folder, review, body }
    }

    fn subject(&self, tool: &Value, root: &str) -> Option<ApprovalSubject> {
        let raw = &tool["rawInput"];
        if runs(self.name, tool) {
            let command = raw["command"].as_str().or_else(|| self.body.first().copied()).filter(|command| !command.trim().is_empty())?;
            let mut extra = vec![];
            if let Some(text) = raw["description"].as_str() {
                extra.push(text.to_owned());
            }
            if raw["run_in_background"] == true {
                extra.push(phrase!("Runs in the background", "Выполняется в фоне").to_owned());
            }
            for (key, value) in raw.as_object().into_iter().flatten() {
                if !matches!(key.as_str(), "command" | "cwd" | "description" | "run_in_background") && !value.is_null() {
                    extra.push(format!("{key}: {value}"));
                }
            }
            let cwd = raw["cwd"].as_str().or(self.folder).unwrap_or(root);
            return Some(ApprovalSubject::Command { command: command.to_owned(), cwd: Some(cwd.to_owned()), kind: CommandRequest::Run, extra });
        }
        if self.name == "ExitPlanMode" {
            let plan = self.plan().1;
            return (!plan.is_empty()).then(|| ApprovalSubject::Tool { name: self.name.to_owned(), input: plan.to_owned() });
        }
        let mut changes = tools::changes(self.name, tool);
        if changes.is_empty() && self.name == "Write" {
            if let (Some(path), Some(content)) = (tool["locations"][0]["path"].as_str(), self.body.first()) {
                changes = vec![crate::acp::tools::patch(path, ChangeKind::Add, "", content)];
            }
        }
        if !changes.is_empty() {
            return Some(ApprovalSubject::Edit { changes });
        }
        let given = raw.as_object().is_some_and(|fields| !fields.is_empty());
        if !given && (self.name == "Write" || field(tool, "kind") == "edit") {
            return None;
        }
        let input = if given { serde_json::to_string_pretty(raw).ok()? } else { self.body.join("\n") };
        let paths = items(&tool["locations"]).iter().filter_map(|l| l["path"].as_str()).filter(|path| !input.contains(path));
        let input = paths.chain([input.as_str()].into_iter().filter(|text| !text.is_empty())).collect::<Vec<_>>().join("\n");
        (!self.name.is_empty() && !input.is_empty()).then(|| ApprovalSubject::Tool { name: self.name.to_owned(), input })
    }

    fn plan(&self) -> (Option<&'a str>, &'a str) {
        let text = self.body.first().copied().unwrap_or_default();
        match text.strip_prefix(PLAN).and_then(|rest| rest.split_once("\n\n")) {
            Some((path, plan)) => (Some(path), plan.trim_end()),
            None => (None, text.trim_end()),
        }
    }
}

struct Place {
    scope: Scope,
    turn: Option<NativeId>,
    operation: Option<NativeId>,
    shown: bool,
    detached: bool,
}

impl AcpAdapter {
    fn kimi_place(&mut self, raw: &str, agent: Option<&str>, out: &mut Outbox) -> Option<Place> {
        if let tools::Origin::Main(number) = tools::origin(raw) {
            let call = self.kimi.as_ref().and_then(|kimi| kimi.calls.get(raw));
            if let Some(worker) = call.filter(|call| call.quiet && call.operation.background).and_then(|call| call.worker.as_ref()) {
                return Some(Place { scope: Scope::Worker(worker.id.clone()), turn: None, operation: call.map(|call| call.key.clone()), shown: false, detached: true });
            }
            let (operation, shown) = (call.map(|call| call.key.clone()), call.is_some_and(|call| !call.quiet));
            if self.turn.is_none() && !self.kimi_turn(number, out) {
                return None;
            }
            self.begin(out);
            let turn = self.turn.as_ref().filter(|turn| !turn.cancelling)?.id.clone();
            return Some(Place { scope: Scope::Foreground, turn: Some(turn), operation, shown, detached: false });
        }
        let operation = Some(NativeId::from(raw));
        let running = self.kimi.iter().flat_map(|kimi| kimi.calls.values()).filter(|call| call.worker.as_ref().is_some_and(|worker| worker.kind == WorkerKind::Agent)).collect::<Vec<_>>();
        let named = running.iter().filter(|call| agent == Some(call.label.as_str())).collect::<Vec<_>>();
        let owner = match (named.as_slice(), running.as_slice()) {
            ([call], _) => Some(**call),
            (_, [call]) => Some(*call),
            _ => None,
        };
        if let Some((call, worker)) = owner.and_then(|call| Some((call, call.worker.as_ref()?))) {
            if !call.operation.background && self.turn.as_ref().is_none_or(|turn| turn.cancelling) {
                return None;
            }
            return Some(Place { scope: Scope::Worker(worker.id.clone()), turn: Some(call.key.clone()), operation, shown: false, detached: call.operation.background });
        }
        let turn = self.turn.as_ref().filter(|turn| turn.started && !turn.cancelling).map(|turn| turn.id.clone());
        Some(Place { scope: Scope::Foreground, detached: turn.is_none(), turn, operation, shown: false })
    }

    pub(in crate::acp) fn kimi_request(&mut self, rpc: &Value, params: &Value, form: bool, out: &mut Outbox) {
        if self.probe || !self.same_session(params) {
            out.write_urgent(self.session, None, cancelled(rpc, form));
            return;
        }
        if crate::hidden_text(params) || params.to_string().len() > PARAMS {
            self.decline_request(rpc, params, form, out);
            return;
        }
        let tool = &params["toolCall"];
        let card = Card::new(tool);
        let Some(place) = self.kimi_place(field(if form { params } else { tool }, "toolCallId"), card.agent, out) else {
            out.write_urgent(self.session, None, cancelled(rpc, form));
            return;
        };
        let (subject, options) = if form {
            let choices = vec![ApprovalOption { id: "accept".into(), kind: ApprovalChoice::Answer, detail: None }, ApprovalOption { id: "decline".into(), kind: ApprovalChoice::Deny, detail: None }];
            (forms::questions(params), Some(choices))
        } else {
            (card.subject(tool, &self.spec.cwd.path), options(params))
        };
        let (Some(subject), Some(options)) = (subject, options) else {
            self.decline_request(rpc, params, form, out);
            return;
        };
        let mut notes = vec![];
        if let Some(agent) = card.agent {
            notes.push(format!("{} · {agent}", phrase!("Subagent", "Субагент")));
        }
        notes.extend(card.review.map(str::to_owned));
        if !form && card.name == "ExitPlanMode" {
            let (path, plan) = card.plan();
            notes.extend(path.map(str::to_owned));
            if !plan.is_empty() {
                let key = place.operation.clone().unwrap_or_else(NativeId::unique);
                out.emit(self.session, place.scope.clone(), AgentEvent::PlanProposed { key, text: tools::capped(plan, 256 << 10).into() });
            }
        }
        let reason = (!notes.is_empty()).then(|| notes.join("\n"));
        let Place { scope, turn, operation, shown, detached } = place;
        self.offer(rpc, params, form, Offer { scope, subject, options, operation, shown, reason, turn, detached }, out);
    }
}
