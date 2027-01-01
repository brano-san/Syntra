const http = require("node:http");
const marker = /launch job \d|launch agent|child task|question [a-z]+|long task|long answer|advice [a-z]+|drop stream|todo list|missing file|live output|endless job|fill context|<task-notification>/;
let sequence = 0;
let dropped = false;
const server = http.createServer((request, response) => {
    let input = "";
    request.on("data", data => {
        if (input.length + data.length > 4 * 1024 * 1024) return request.destroy();
        input += data;
    });
    request.on("end", () => {
        const { model, stream, messages } = JSON.parse(input);
        if (!stream || model !== "glm-test") return response.writeHead(400).end();
        const id = "call-" + ++sequence;
        response.writeHead(200, {"Content-Type": "text/event-stream"});
        const frame = (choices, extra = {}) => response.write("data: " + JSON.stringify({
            id, object: "chat.completion.chunk", model, created: 1, choices, ...extra
        }) + "\n\n");
        const finish = (reason, prompt_tokens = 100) => {
            frame([{index: 0, delta: {}, finish_reason: reason}]);
            frame([], {usage: {prompt_tokens, completion_tokens: 10, total_tokens: prompt_tokens + 10}});
            response.end("data: [DONE]\n\n");
        };
        const say = (content, tokens) => {
            frame([{index: 0, delta: {role: "assistant", content}, finish_reason: null}]);
            finish("stop", tokens);
        };
        const call = (name, args) => {
            frame([{index: 0, delta: {tool_calls: [{index: 0, id, type: "function", function: {name, arguments: JSON.stringify(args)}}]}, finish_reason: null}]);
            finish("tool_calls");
        };
        const start = messages.findLastIndex(message => message.role === "user" && marker.test(JSON.stringify(message)));
        const prompt = JSON.stringify(messages[start] ?? {});
        const answered = messages.slice(start + 1).some(message => message.role === "tool");
        const job = prompt.match(/job (\d)/)?.[1];
        if (prompt.includes("<task-notification>")) {
            if (!job) return say("Agent report received");
            if (!answered) return call("Write", {file_path: `autonomous-${job}.txt`, content: "background turn"});
            return setTimeout(() => say(`Autonomous result ${job}`), 6000);
        }
        if (prompt.includes("drop stream")) {
            if (dropped) return say("Whole answer");
            dropped = true;
            frame([{index: 0, delta: {role: "assistant", content: "Broken beginning"}, finish_reason: null}]);
            return setTimeout(() => response.destroy(), 1500);
        }
        if (prompt.includes("todo list")) {
            if (!answered) return call("TodoWrite", {todos: [{content: "Read notes", status: "completed", priority: "high"}, {content: "Write report", status: "in_progress", priority: "low"}]});
            return say("List is ready");
        }
        if (prompt.includes("missing file")) {
            if (!answered) return call("Read", {file_path: "no-such-file.txt"});
            return say("File is missing");
        }
        if (prompt.includes("live output")) {
            if (!answered) return call("Bash", {command: "echo early line; sleep 8; echo late line", description: "live output"});
            return say("Output is over");
        }
        if (prompt.includes("endless job")) {
            if (!answered) return call("Bash", {command: "sleep 300", description: "endless work", run_in_background: true});
            return say("Endless started");
        }
        if (prompt.includes("fill context")) return say("Context is full", 990000);
        if (prompt.includes("launch job")) {
            if (!answered) return call("Bash", {command: "sleep 4; echo finished", description: `job ${job}`, run_in_background: true});
            return say(`Started number ${job}`);
        }
        if (prompt.includes("launch agent")) {
            if (!answered) return call("Agent", {description: "helper", prompt: "child task", subagent_type: "general-purpose", run_in_background: true});
            return say("Agent started");
        }
        if (prompt.includes("child task")) {
            if (!answered) return setTimeout(() => call("Write", {file_path: "child.txt", content: "child"}), 5000);
            return say("Child finished");
        }
        if (prompt.includes("advice ")) return say("Followed advice " + prompt.match(/advice ([a-z]+)/)[1]);
        if (prompt.includes("long task")) {
            if (!answered) return call("Bash", {command: "sleep 6; echo finished", description: "long task"});
            return say("Long task finished");
        }
        if (prompt.includes("long answer")) return setTimeout(() => say("Long answer finished"), 6000);
        say("Answer to " + (prompt.match(/question ([a-z]+)/)?.[1] ?? "nothing"));
    });
});
server.listen(0, "127.0.0.1", () => console.log(server.address().port));
process.stdin.on("end", () => process.exit(0)).resume();
