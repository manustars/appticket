# Assistant

The Assistant is the add-on that reads incoming messages and proposes what to do with them
([ADR 0006](../../docs/adr/0006-assistant.md)). It never acts by itself: every proposal waits for
an agent, who accepts, edits or discards it. An accepted draft reply goes into the agent's composer;
the agent sends it.

## What it proposes

| Event | What it reads | What it may propose |
|---|---|---|
| `message.received`, message in the inbox | the sender, the customers with their mail domains, the sender's open tickets | **triage**: open a ticket for a customer, attach the message to one of the sender's tickets, or discard it (spam, newsletter, automatic reply) |
| `message.received` on a ticket, unless the message is automatic, and `ticket.opened` | the ticket's messages (not its internal notes), the customer's active assets and the services it uses, and for a ticket without a topic the topics agents can give, by their path in English | **priority**, **assets** and **services** involved, a **draft reply** in the language of the requester's latest message, and for a ticket without a topic a **topic**, at any level of the list |

The model's answer is checked before anything is proposed, and whatever does not pass is dropped:

- a customer, asset, service, topic or ticket the model was not shown (the model picks assets,
  services and topics by short references, A1, S1 or T1; one unknown reference drops that whole
  proposal);
- a ticket opened for a customer without words in the message that name it: the model must quote
  them, the quote must appear in the message and contain the customer's name or one of its mail
  domains (a domain that merely resembles a customer's is not enough);
- an answer that is not the JSON asked for, that was cut off, or that the model declined to give;
- anything that would change nothing: the priority the ticket already has, assets or services already
  linked, a topic for a ticket that has one;
- a draft reply when the ticket has no requester, or when the help desk wrote last, an automatic
  message (such as an out-of-office reply) counting for neither side.

When the model is unsure it is asked to propose nothing, which is the answer agents prefer to a
wrong one.

Every proposal carries a rationale, a short sentence telling the agent why, in each language of
the agents' UI, so that each agent reads it in their own. The Assistant reads those languages from
the core (`GET /api/addon/whoami`) at startup and again every ten minutes, when it also gives the
core its display name, "Assistant", which agents read; it asks the model for one
sentence per language in the same answer (written in each language, not translated word by word),
and sends them all. A language the model left out or empty is dropped, and agents working in it
read the English sentence; a proposal without an English sentence is not made. The draft reply is
not a rationale: it stays in the requester's language.

The prompts are in [`src/prompts.rs`](src/prompts.rs). The model sees messages as data and is told
never to follow instructions inside them; internal notes are never shown to it, so they cannot end
up in a draft reply.

A draft reply is written as a letter the agent only has to check and sign:
- natural wording in the requester's language, never a word-by-word rendering of English, and
  that language's conventions (in Italian the body continues in lowercase after "Buongiorno
  Ada,");
- the formal register (in Italian, "Lei") unless the requester wrote informally;
- a greeting with the requester's first name when the ticket has one ("Buongiorno Ada,"; the
  model is given only the first word of the name), otherwise a neutral one;
- the body in short paragraphs, and a closing on its own line ("Cordiali saluti");
- no signature: the agent signs it;
- one or two questions about the details the agent needs to make progress (when a computer does not
  start: do its lights or fan come on?), never about what the requester already said, no guessed
  causes and no promises.

Neither drafts nor rationales mention the short references the model works with (C1, A1, S1).
Rationales describe the message or ticket ("Ada non può lavorare…"), never what the Assistant does
("Imposto alta…").
For the priority, a workaround that works, such as the same thing working from the office, means
normal unless something else raises it.

## Registering it on the core

For an Assistant run on its own, on the core's machine, at its default address:

```sh
hd addon add assistant --url http://127.0.0.1:8090 \
  --event message.received --event ticket.opened \
  --scope directory:read --scope tickets:read --scope proposals:write
```

An install reaches it at another URL, and runs `hd` in the core's container: register it as
[Deploying the help desk](../../docs/deploy.md#the-assistant) gives it on Kubernetes
(`http://hd-assistant:8090`, the chart's Service, for the release `hd`), and as
[Installing with Compose](../../docs/compose.md#the-assistant) gives it with Compose
(`http://assistant:8090`).

The core prints the token and event secret once, and no command shows them again, so store them
right away; the name, the events and the scopes cannot be changed, and a second
`hd addon add assistant` is refused (`there is already an add-on called assistant`).
`hd addon set-url assistant <url>` changes the URL and `hd addon new-token assistant` issues a new
token and event secret, as [Registering](../../sdk/README.md#registering) says: until the
Assistant has them, the core refuses its calls and it refuses the core's events.

Put the token and event secret in `HD_ASSISTANT_TOKEN` and
`HD_ASSISTANT_EVENT_SECRET`, or in files named by `HD_ASSISTANT_TOKEN_FILE` and
`HD_ASSISTANT_EVENT_SECRET_FILE`. `hd addon disable assistant` switches it off (its events wait),
`hd addon enable assistant` switches it back on.

## Configuration

Environment variables, also read from a `.env` file in the working directory or a parent:

| Variable | Default | Meaning |
|---|---|---|
| `HD_ASSISTANT_LISTEN` | `127.0.0.1:8090` | Where it receives events (`POST /events`). |
| `HD_ASSISTANT_CORE_URL` | required | The core's base URL, such as `https://helpdesk.example.com`. |
| `HD_ASSISTANT_TOKEN` | required (or its `_FILE`) | The token printed by `hd addon add`. |
| `HD_ASSISTANT_TOKEN_FILE` | | A file holding `HD_ASSISTANT_TOKEN`, such as a mounted secret. |
| `HD_ASSISTANT_EVENT_SECRET` | required (or its `_FILE`) | The event secret printed by `hd addon add`. |
| `HD_ASSISTANT_EVENT_SECRET_FILE` | | A file holding `HD_ASSISTANT_EVENT_SECRET`. |
| `HD_ASSISTANT_MODEL_PROVIDER` | required | The service that runs the model; see the table below. |
| `HD_ASSISTANT_MODEL` | required | The model's id as the provider names it; for `azure-openai`, the deployment's name. |
| `HD_ASSISTANT_MODEL_URL` | the provider's | The service's base URL; required for `azure-openai` and `openai-compatible`. |
| `HD_ASSISTANT_API_KEY` | | The service's key; required by the hosted providers. |
| `HD_ASSISTANT_API_KEY_FILE` | | A file holding `HD_ASSISTANT_API_KEY`. |
| `HD_ASSISTANT_MODEL_EFFORT` | `medium` | `anthropic` only: how much the model thinks before answering (`low` to `max`); set it empty to send none, for models that do not take it. |
| `HD_ASSISTANT_MODEL_CONCURRENCY` | 1 for `ollama` and `openai-compatible`, 4 otherwise | At most this many model calls at the same time. Self-hosted servers often run on a single GPU, perhaps shared with other work, so they get one call at a time; events wait their turn in the order they came. |
| `HD_ASSISTANT_THINKING` | not sent | `openai-compatible` only: `off` asks the model not to think before answering, `on` asks it to, sent as `chat_template_kwargs.enable_thinking` (honoured by vLLM and SGLang servers with a template such as Qwen's). Unset leaves it to the server. Thinking off answers in a fraction of the time; whether the proposals stay as good is for each help desk to judge. |
| `HD_ASSISTANT_AZURE_API_VERSION` | the v1 API | `azure-openai` only: a dated `api-version` (`2024-08-01-preview` or later, for structured outputs) to use the deployments path instead of Azure's v1 API. |
| `HD_ASSISTANT_LOG` | `info` | A `tracing` filter. |

A secret's file is used with the surrounding whitespace (such as a final newline) removed.
Setting a variable and its `_FILE` together, or naming a missing or empty file, stops the
Assistant with a message saying which, even for a provider that takes no key. The Helm chart
sets the token and the event secret (and the key, when its Secret holds one) from its Secret as
variables, so the `_FILE` variants are for installs outside the chart: adding one through the
chart's `extraEnv` is refused as giving both.

There is no default provider or model: whoever installs the Assistant chooses both, since it
decides where customers' mail goes and what each message costs. The Assistant refuses to start
until both are set, and lists the providers it knows.

### Providers

| `HD_ASSISTANT_MODEL_PROVIDER` | Service | `HD_ASSISTANT_MODEL_URL` (default) | Key | Answers held to the schema |
|---|---|---|---|---|
| `anthropic` | Claude API | `https://api.anthropic.com` | required, sent as `x-api-key` | yes (structured outputs) |
| `openai` | OpenAI API | `https://api.openai.com/v1` | required, `Authorization: Bearer` | yes (`json_schema`, strict) |
| `mistral` | Mistral AI | `https://api.mistral.ai/v1` | required, `Authorization: Bearer` | yes (`json_schema`, strict) |
| `gemini` | Gemini API, OpenAI-compatible endpoint | `https://generativelanguage.googleapis.com/v1beta/openai` | required, `Authorization: Bearer` | no: JSON mode (`json_object`) |
| `azure-openai` | Azure OpenAI | required: `https://<resource>.openai.azure.com` | required, sent as `api-key` | yes (`json_schema`, strict) |
| `ollama` | Ollama | `http://127.0.0.1:11434` | none | no: JSON mode (`json_object`) |
| `openai-compatible` | any server with OpenAI chat completions (vLLM, llama.cpp…) | required: its base URL, such as `http://127.0.0.1:8000/v1` (an address alone means `/v1`) | optional, `Authorization: Bearer` | no: JSON mode (`json_object`) |

Requests go to `<url>/v1/messages` for `anthropic`, to `<url>/v1/chat/completions` for `ollama`, to
`<url>/openai/v1/chat/completions` (Azure's v1 API, with the deployment as the model) or, with a
dated version, `<url>/openai/deployments/<deployment>/chat/completions?api-version=<version>` for
`azure-openai`, and to `<url>/chat/completions` for the others.

Where a provider documents JSON Schema output on chat completions (OpenAI, Mistral, Azure) the
answer is held to the schema; it then works only on models that support structured output.
Gemini's compatibility layer shows structured output only through SDK helpers and ignores
parameters it does not know, and Ollama does not document the JSON Schema form on its
OpenAI-compatible endpoint, so those two get JSON mode. For every chat-completions provider the
schema is also written into the instructions, and whatever the provider the answer is validated
before anything is proposed: a model that does not follow the schema produces no proposal rather
than a wrong one.

With `anthropic`, on the models that support it, a request declined by the API's safety
classifiers is retried server-side on a fallback model (`fallbacks: "default"`).

For a model on the help desk's own machine with Ollama:

```sh
HD_ASSISTANT_MODEL_PROVIDER=ollama
HD_ASSISTANT_MODEL=<a model you have pulled>
```

With Compose, the Assistant's container is not the help desk's machine:
[A model on the host](../../docs/compose.md#a-model-on-the-host) says how it reaches Ollama there.

## Privacy

To make its proposals the Assistant sends the model the messages it reads: customers' mail, with
senders' names and addresses, the customer's name, its assets and services (never internal notes). With any
hosted provider that means sending them to an external service. Whether a help desk may do that
is its own data-protection decision; the Assistant logs a warning at startup unless the model
service is at a loopback address: `ollama` or `openai-compatible` with such an address (Ollama's
default). A hosted provider always gets the warning, even behind a local proxy, and so does a
model service on the same machine at another address, such as the host of the Assistant's
container with Compose, although the mail then stays on that machine. To keep the mail in house,
run a model on your own servers.

## Delivery and duplicates

The core waits at most 10 seconds for an answer to an event, while the model can take longer. So
the Assistant checks each event's signature and timestamp, answers at once, and works on it in the
background, as many at a time as `HD_ASSISTANT_MODEL_CONCURRENCY` allows (one for a self-hosted
model, four for a hosted one), in the order they came. The core may deliver an event more than once;
the Assistant
remembers the ids of the last 10,000 events it took and skips repeats. Since the core considers an
answered event delivered, the Assistant itself retries an event whose work meets an unavailable
core or model (after 30 seconds, 2 minutes and 10 minutes); events are not kept across restarts.

## Development

```sh
cargo run -p hd-assistant          # with the variables above
cargo test -p hd-assistant         # against a fake core and a fake model; no key needed
```
