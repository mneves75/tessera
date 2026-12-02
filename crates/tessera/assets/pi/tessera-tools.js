// Tessera's agent-mode tools for pi (ADR 0021). This file holds no policy: every call is handed
// to Tessera as an `input` dialog titled "tessera-tool" (pi docs/rpc-extension-ui.md), and
// Tessera's answer is the tool's result. Tessera refuses whatever its policy does not allow.
import { Type } from "typebox";

const TITLE = "tessera-tool";
const document = Type.String({ description: "A document id from tessera_list_open_documents" });

const TOOLS = [
  {
    name: "tessera_list_open_documents",
    description: "List the documents open in Tessera, with their ids.",
    parameters: Type.Object({}),
  },
  {
    name: "tessera_read_document",
    description:
      "Read an open document by id. Long documents come in parts; pass offset to read on.",
    parameters: Type.Object({
      document,
      offset: Type.Optional(Type.Integer({ minimum: 0 })),
    }),
  },
  {
    name: "tessera_propose_edit",
    description:
      "Propose replacing old_text, which must occur exactly once, with new_text in an open document. The user applies or rejects it.",
    parameters: Type.Object({ document, old_text: Type.String(), new_text: Type.String() }),
  },
  {
    name: "tessera_find",
    description: "Find literal text in an open document; returns the matching lines.",
    parameters: Type.Object({ document, text: Type.String() }),
  },
];

export default function (pi) {
  for (const tool of TOOLS) {
    pi.registerTool({
      ...tool,
      label: tool.name,
      promptSnippet: tool.description,
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        const call = JSON.stringify({ tool: tool.name, arguments: params ?? {} });
        const answer = ctx.hasUI ? await ctx.ui.input(TITLE, call) : undefined;
        const text = answer === undefined ? "Tessera refused the call." : answer;
        return { content: [{ type: "text", text }], details: {} };
      },
    });
  }
}
