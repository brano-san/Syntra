const http = require("node:http");
let sequence = 0;
const requests = new Map();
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
        const frame = (choices, extra = {}) => response.write("data: " + JSON.stringify({
            id, object: "chat.completion.chunk", model, created: 1, choices, ...extra
        }) + "\n\n");
        const chunk = delta => frame([{index: 0, delta, finish_reason: null}]);
        const start = messages.findLastIndex(message => message.role === "user" && /test (write|read|stop|resume)/.test(JSON.stringify(message)));
        const previous = messages.slice(start + 1).findLast(message => message.role === "tool" && requests.has(message.tool_call_id));
        const prompt = previous ? requests.get(previous.tool_call_id) : JSON.stringify(messages[start] ?? {});
        if (previous) requests.delete(previous.tool_call_id);
        const read = prompt.includes("test read");
        const variant = ["reject", "scoped", "full"].find(name => prompt.includes("test write " + name));
        const tool = !previous && messages.at(-1).role !== "tool" && (read || prompt.includes("test write"));
        response.writeHead(200, {"Content-Type": "text/event-stream"});
        if (tool) {
            requests.set(id, prompt);
            chunk({tool_calls: [{index: 0, id, type: "function", function: {name: read ? "Read" : "Write",
                arguments: JSON.stringify(read ? {file_path: "proof.txt"} : {file_path: (variant || "proof") + ".txt", content: "permission verified"})}}]});
        } else {
            chunk({role: "assistant", content: prompt.includes("test stop") ? "Stopping fixture" : "Local model "});
            if (prompt.includes("test stop")) return;
            const text = read && JSON.stringify(previous ?? messages.at(-1)).includes("permission verified") ? "Read verified"
                : variant ? variant + " complete" : prompt.includes("test resume") ? "Session resumed" : "reply " + sequence;
            chunk({content: text});
        }
        frame([{index: 0, delta: {}, finish_reason: tool ? "tool_calls" : "stop"}]);
        frame([], {usage: {prompt_tokens: 100, completion_tokens: 10, total_tokens: 110}});
        response.end("data: [DONE]\n\n");
    });
});
server.listen(0, "127.0.0.1", () => console.log(server.address().port));
process.stdin.on("end", () => process.exit(0)).resume();
