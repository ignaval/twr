//! The hub's Unix socket server: NDJSON requests per [`twr_core::proto`].
//!
//! Methods (params -> result):
//!
//! | method              | params                                              | result |
//! |---------------------|-----------------------------------------------------|--------|
//! | `hello`             | `{client, token?, protocol?}`                       | `{client, identity, workspace, workspace_name, hub_session, why?}` (`why`: for an agent's connection, why it counts as one, [`Conn::why`]; `hub_session`: this hub process's random identity, `Hub::session`) |
//! | `hub.info`          | -                                                   | `{version, build, checkpoint_build, runner_protocol, drainable_protocols, listening, pid, db, started_at, hub_session, threads, control_head, open_attention, orchestrator, boxes: [{name, transport, state, online, version, refused, last_error, notes, os, arch, build, running_build, switch_pending, restart_pending, epoch, launch, drain, agents}], agents, accounts, client, identity, why?, warnings}` (`why`: as `hello`'s; `accounts`: every runtime's, without directories, `hub::accounts`; the orchestrator and agents get each box's `name, state, online, version, agents` only, and of each agent `runtime, found, login`: `hub::box_agents`) |
//! | `hub.glance`        | -                                                   | `{workspace, threads, running, permissions, questions, active, orchestrator: {id, name, status, preview, preview_seq} \| null}`: the hub's counts in one call, for the TUI's workspace sidebar (`hub::glance`) |
//! | `box.add`           | `{name}` (users only)                               | `{box, transport, listening}`: box `name` of `config.toml` / `boxes.toml`, read again, added to the running hub (`hub::boxes`) |
//! | `box.install`       | `{name}` (users only)                               | `{box}`: SSH box `name`'s supervisor tries again now (`crate::ssh_box`) |
//! | `box.restart`       | `{box}` (users only)                                | `{box, epoch}`: SSH box `box`'s supervisor ends its session and connects again with the relay's `--restart` (`crate::ssh_box`); `epoch`: the connection replaced |
//! | `box.token`         | `{box}` (users only)                                | `{box, changed, accepting}`: token box `box` takes its token from `config.toml` / `boxes.toml` again, or none when they no longer give it one; a change drops its runner connection (`hub::boxes`). Never the token |
//! | `box.agents`        | `{box, refresh?}` (`refresh`: users only)           | `{box, online, agents}`: the box's agent CLIs (`local`: the hub's own), probed again first with `refresh` (`hub::box_agents`); the orchestrator and agents see `runtime, found, login` of each |
//! | `hub.shutdown`      | `{if_idle?}`                                        | `{ok: true, if_idle}` (then the hub stops); with `if_idle` (the TUI's Delete), only while nothing would be lost, else `conflict` saying what |
//! | `config.show`       | -                                                   | the configuration the hub loaded, from an allowlist (`hub::config_view`): no token, `env` value, preset command line, `ssh` destination or TLS file; `env` tables as `env_names` (not for agents) |
//! | `config.set`        | `{key, value}` (`key` dotted, `value` a boolean, number or string; a device needs `admin`; not for agents) | `{status: "applied", key, value, before, effect}`, or for the orchestrator and a key that goes on the confirm card `{status: "needs_confirmation", key, value, before, effect, message}`: one key of `config.toml` set, its comments and the rest of the file kept, and `config.changed` recorded (`hub::config_set`). The orchestrator's only in a turn of the user's latest message (`relay_forbidden` otherwise); boxes, `hub.tls`, `env` entries, command lines and secret-looking values are refused for everyone (`bad_request`) |
//! | `thread.spawn` | `{operation_id, request: <thread.new params>, prompt?}` | durable operation (pending/complete/error) |
//! | `thread.spawn_status` | `{operation_id}` | durable operation |
//! | `conversation.search` | `{query, thread?, before?:event_id, limit?}` | literal case-insensitive search across messages, tool output and decisions, including archive; `{items, next, more, workspace}` |
//! | `thread.event_context` | `{thread, event_id, before?, after?, query?}` | exact event plus nearby events in its recorded workspace/thread, including archive |
//! | `thread.transcript` | `{thread, turn?, since_seq?, limit?}` | filtered semantic events (reasoning, `turn.withdrawn` and `turn.interrupted` included, streamed deltas not), default latest turn |
//! | `thread.first_final` | `{thread, turn, item}` | `{seq: number \| null}`: earliest nonblank `final_answer` final for the exact turn and runtime item, after hydration, in the log or archive (including late finals). Older hubs return unknown method. |
//! | `thread.new`        | `{project, runtime?, name?, mode?, model?, effort?, aliases?, box?, worktree?, no_worktree?, base?}` | thread object |
//! | `thread.list`       | -                                                   | `[thread object]` |
//! | `thread.get`        | `{thread}`                                          | thread object + `attention: [item]` |
//! | `thread.send`       | `{thread, prompt}`                                  | `{thread, queued, ref, turn, pending, dispatch_error?}` |
//! | `say`               | `{message, focused?, seen_gseq?, to?, suggested?, voice?, voice_confirm?: {session}}` | `{action, thread?, thread_name?, ref?, turn?, attn_id?, options?, answer?, decision_ids}`; a spoken answer handed back (`action: "confirm"`) with `voice_confirm` (a session of `voice.session`) also carries `proposal` (one answer to one speakable item) or `screen_only: true, screen_only_reason, attn_id`, or `voice_session_lost: true` when the session is not (or no longer) the client's (`hub::voice`) |
//! | `message.withdraw`  | `{thread, ref}` (users only)                        | `{withdrawn: true, state: "queued" \| "running", thread, thread_name, ref, prompt, turn?}` or `{withdrawn: false, reason: "acted" \| "ended" \| "uninterruptible" \| "withdrawn" \| "unknown", message, thread, thread_name, ref, turn?}` (`hub::withdraw`) |
//! | `message.send_now`  | `{thread, ref}` (users only)                        | `{sent_now: true, state: "interrupting" \| "started" \| "waiting", thread, thread_name, ref, turn?, message?}` or `{sent_now: false, reason: "unknown" \| "not_next" \| "uninterruptible", message, ...}`: runs the next queued message now, interrupting the turn that runs (`hub::queue`) |
//! | `thread.compact`    | `{thread, offers?}` (users only)                    | `{thread, thread_name, state: "started" \| "queued", turn?, already?}`: compacts the thread's context in a turn of its own, now or after its running turn and the messages queued before (`hub::compact`); refused for a runtime that cannot, a remote box, a thread with no session, parked or attached. With `offers: "on" \| "off"`, compacts nothing: turns the hub's offers to compact the thread's context once its prompt cache expired on or off (`hub::idle_compact`) and returns `{thread, thread_name, offers}` |
//! | `thread.queue`      | `{thread}` (users only)                             | `{thread, thread_name, total, held, newest_mine, items: [{ref, prompt, truncated, from, mine, queued_at}]}`: the queued messages in the order they run (`hub::queue`) |
//! | `shell.run`         | `{thread?, command, cwd?, share?}` (users only)      | the job, as `job.start` returns it, with `cwd`: runs the user's `!` command in a dive's worktree or the orchestrator view's folder (`hub::shell`) |
//! | `shell.cd`          | `{cwd?, dir?}` (users only)                         | `{cwd}`: the orchestrator view's folder `dir` names from `cwd` (`hub::shell`) |
//! | `suggest.next`      | `{thread, turn, model}` (users only)                | `{thread, turn, model, suggestion, reason?, cached, stats}`: a likely next message of the user's after turn `turn` ended, from `claude -p` with the user's login (`hub::suggest`) |
//! | `summary.thread`    | `{thread, models?, every_secs}` (users only)        | `{thread, summary, basis, runtime, model, cached, reason?, next_after_secs?, stats}`: one line on where a worker thread stands, from its state, activity and routine updates, by the small model a suggestion uses (`hub::summary`, `twr_core::proto::SummaryThreadResult`) |
//! | `thread.stop`       | `{thread}`                                          | `{thread, stopping, box_offline?, dropped_prompts}` |
//! | `thread.set_mode`   | `{thread, mode}`                                    | `{thread, thread_name, mode, previous, changed, applies?, message?, dispatch_error?}` (the orchestrator: or `{status: "needs_confirmation", ...}`) |
//! | `thread.set_model`  | `{thread, runtime?, account?, outside_pin?, model?, effort?}` (at least one; blank or `default` = the runtime's default; with another `runtime`, one left out is that runtime's default; the orchestrator's thread: the user's model and effort only, changed in place, `hub::model`) | `{thread, thread_name, runtime, previous_runtime, runtime_changed, model, effort, previous_model, previous_effort, changed, applies?, message?, dispatch_error?}` |
//! | `thread.rename`     | `{thread, name}` (a worker thread; the name free and valid as for `thread.new`) | `{thread, thread_name, previous, changed, worktree, branch, message}` (`thread.renamed`; the worktree and branch keep their names) |
//! | `thread.delete`     | `{thread}` or `{threads: [string]}` (one to 32)      | `{status: "needs_confirmation", threads: [{thread, thread_name, pending, worktree?, branch?, dirty_files?, hidden_changes?, ignored?, ignored_entries?, head_only_commits?, branch_only_commits?, checkout?, checkout_only_commits?, shared?, existing_branch?, worktree_missing?, worktree_unchecked?}], thread, thread_name, attn_id, revision, summary, options, existing, replaces?, message}` (a delete card for all of them; nothing is deleted until the user confirms it; `thread` / `thread_name`: the first thread's) |
//! | `thread.land`       | `{threads: [string]}` (one to 8)                    | `{status: "needs_confirmation", card: {attn_id, revision, summary}, existing, threads: [{thread, name, project, branch, base, tip, base_tip, commits: [{id, subject}], commit_count, files, insertions, deletions, open_risks?}], message}` (a land card for all of them; nothing is merged until the user confirms it, `hub::land`) |
//! | `trash.list`        | -                                                   | `{items: [{item, short, thread, thread_name, project, box, deleted_at, deleted_at_ms, purge_at, purge_at_ms, bytes, size, losses, worktree, branch, dir, incomplete?, kept?, box_offline?}], keep_days, bytes, size, unavailable: [{box, error}], message}` (oldest first) |
//! | `trash.empty`       | `{items?: [string], all?, dry_run?}` (users only)   | `{purged: [{item, short, thread_name, box, bytes}], failed: [{item, box, error}], bytes, size, message}`; with `dry_run` nothing is purged: `{dry_run: true, items: [item as in trash.list], bytes, size, message}` (clients purge exactly those ids after asking) |
//! | `trash.restore`     | `{item, as?}` (users only)                          | `{thread, thread_name, previous_name, item, box, worktree, branch, checkout?, notes, skipped, session_id, message}` |
//! | `log.compact`       | `{vacuum?, drop_checkpoints?}` (users only)         | `{rows, bytes, kinds, purged_threads, turns, blobs, blob_bytes, archived, batches, longest_batch_ms, plan_ms, copy_ms, delete_ms, sweep_ms, total_ms, freed_pages, vacuum?: {ms, before, after, incremental_set}, checkpoints_dropped, skipped?}`: the agent events `[log]` lets go moved to `archive.db` now (`hub::prune`) |
//! | `log.stats`         | - (users only)                                      | `{db, archive, checkpoints, backlog: {head, full, compacted}, retention_days, archive_on, next}`: sizes of the log and what the next compaction moves (`hub::prune`) |
//! | `orchestrator.show` | -                                                   | `{available, runtime, model, model_actual, effort, account, account_shown, account_removed?, thread, name, status, live, configured: {runtime, model, account}, access, running_access, retired, runtimes}` (`account_removed`: true while the current orchestrator's account is removed; `access`: its access level as last set, `limited` or `full`; `running_access`: the level its live runtime started with, null when none runs, another one only while it restarts with `access` after its turn) |
//! | `orchestrator.reset` | - (users only)                                      | Fresh session on the current runtime/model, no handoff; same result as `orchestrator.use` with `handoff: null` |
//! | `orchestrator.access` | `{access?: "limited" \| "full"}` (users only; a device needs `admin`) | without `access`: `{access}`; with it: `{access, previous, persisted, persist_error?, restart: "now" \| "after_turn" \| "none"}`: the orchestrator's access level, applied at once (its runtime restarts on its session, after its running turn) and written to `config.toml` (`hub::orch_access`) |
//! | `orchestrator.use`  | `{runtime, model?, effort?, summary?, wait_secs?}` (users only) | `{thread, name, runtime, model, model_actual, effort, previous: {thread, name, runtime, model, model_actual, effort, stopping, dropped_prompts, dropped_messages, dropped_messages_omitted} \| null, started, start_error?, handoff: {turn, bytes, summary, summary_note, exchanges, dropped_exchanges} \| null}` |
//! | `thread.park`       | `{thread, keep?, force?}`                           | `{thread, parked: true, worktree?, worktree_removed, kept_dirty, dirty_files?, kept_reason?, kept, worktree_missing?, worktree_error?, pending}` |
//! | `thread.resume`     | `{thread}`                                          | `{thread, resumed: true, worktree?, worktree_recreated, turn, pending}` |
//! | `attention.respond` | `{attn_id, revision?, answer: "allow" \| {decision, message?}, message?}` or `{attn_id, revision?, option_index, message?}` | the `attention.resolved` event (the orchestrator: or `{status: "needs_confirmation", attn_id, answer, message}`) |
//! | `attention.dismiss` | `{attn_id, revision?}` (users only; hub-raised items only) | the `attention.resolved` event (`by: user`, answer `cancel`) |
//! | `attention.list`    | `{all?}`                                            | `[item + thread_name]` in stack order |
//! | `attention.annotate`| `{attn_id, note}`                                   | the `attention.annotated` event |
//! | `voice.listen`      | `{token, session}` (users only)                     | `{listening: true, window_ms}`: the read-back was said; the proposal's confirmation window (15 s) starts now, once per token; `voice_unknown`, `voice_expired` (none within 60 s of the proposal) (`hub::voice`) |
//! | `voice.confirm`     | `{token, session, phrase}` (users only)             | `{applied: true, attn_id, revision, thread, option, verb, said, event}`: answers a spoken proposal's item as a tap would, recorded with `ext.twr.voice`, once its client listens (`voice.listen`); the token is used up either way; `voice_unknown`, `voice_expired`, `voice_mismatch`, `voice_changed` (`hub::voice`) |
//! | `voice.cancel`      | `{token, session}` (users only)                     | `{cancelled}`: burns the caller's own proposal ("never mind") |
//! | `voice.session`     | - (users only)                                      | `{session}`: a spoken-approval session for this client (its identity and the process that opened its connection), to name in `say` `voice_confirm`, `voice.listen`, `voice.confirm` and `voice.cancel`; it ends when the client's last connection closes (`hub::voice`) |
//! | `voice.session_end` | `{session?}` (users only)                           | `{ended}`: ends the caller's own session `session`, or all of its sessions without one, with their proposals (hands-free stopping; the gateway for a phone whose connection closed) |
//! | `briefing`          | `{workspace?, kind?: "catch_up" \| "needs_me", since?}` | `{workspace, kind, generated_at, since?, lines: [{thread, thread_name, state, text, spoken, attn_id?}], summary, counts}`, composed by the hub, nothing recorded (`hub::briefing`) |
//! | `report.write`      | `{thread, turn?, summary, grade}`                   | `{thread, turn, report, decision, review, summary}` |
//! | `attach.begin`      | `{thread, force?}`                                  | `{thread, lease, argv, cwd, env, session_id, runtime, box?, trust_prompt?}` |
//! | `attach.child`      | `{thread, pid, start_time}` (on the connection that attached) | `{thread}` |
//! | `attach.end`        | `{thread}` (on the connection that attached)        | `{thread, detached: true}` |
//! | `thread.events`     | `{thread, since_seq?, limit?}`                      | `{thread, events: [event], last_seq, next, more}` (archived events too; `thread` may be a deleted thread's id) |
//! | `thread.subscribe`  | `{thread, since_seq?}`                              | ack `{thread, since_seq, head}`, then `{"stream":"thread","event":...}` items |
//! | `control.read`      | `{since?, limit?}`                                  | `{items: [{"stream":"control","gseq","event"}], head, next, more}` |
//! | `control.subscribe` | `{since?, compact?, snapshot?}`                     | ack `{since, head}` (with `compact`: `backlog, compacted: true`; with `snapshot`, from `since` 0 only: `since` the head, `snapshot`, the state at it, and `snapshot_fold`, the fold that made it, else as without it), then `{"stream":"control","gseq":n,"event":...}` items |
//! | `decisions.list`    | `{before?, limit?}`                                 | `{items: [{gseq, event}], more}`: the newest `decision.made` control items before `before`, newest first, hydrated |
//! | `blob.get`          | `{ref, offset?, len?}`                              | `{ref, size, offset, encoding: "utf8" \| "base64", data, eof}` |
//! | `context.read`      | `{project}`                                         | `{project, path, content, hash, bytes, remote, utf8, truncated}` |
//! | `project.files`     | `{project, path?, thread?}`                         | `{project, commit, branch_of, path, entries: [{name, kind, size, utf8?, secret?}], total, more}`: a directory of a committed tree (`hub::project_read`; not for agents) |
//! | `project.read`      | `{project, path, thread?, offset?}`                 | `{project, commit, branch_of, path, kind, content, offset, end, total, utf8?, note?}`: 16 KB of a committed file; secrets, binaries and files over 1 MiB refused |
//! | `project.search`    | `{project, query, path?, thread?, ignore_case?}`    | `{project, commit, branch_of, query, path, hits: [{path, line, text}], more, hidden}` |
//! | `context.set`       | `{project, content, expect_hash?}`                  | `{project, path, hash, bytes, changed}` (`conflict` if `expect_hash` is stale or the file is over 1 MiB) |
//! | `memory.list`       | -                                                   | `{notes: [{name, type, description, updated, by, origin, runtime?, rev, bytes, unconfirmed?}], unreadable: [{name, why}], rev, count, bytes, limits, enabled, dir?}`: the orchestrator's memory (`hub::memory`; not for agents; `dir` for users) |
//! | `memory.read`       | `{name}`                                            | a note of `memory.list` with its `body` |
//! | `memory.save`       | `{name, type, description, body, rev?}`             | `{name, rev, op: saved \| updated, count, bytes}` (`conflict` when `rev` is stale, or missing for a note that exists) |
//! | `memory.forget`     | `{name, rev?}`                                      | `{name, op: forgotten, count}` |
//! | `speech.attach`     | `{device, name, engine, voice?, live?, read?, turn_from?, watermarks?, catchup_secs?}` (users only) | ack `{orchestrator, head, attachment}` (`attachment`: this registration's id, new per attach), then `{"stream":"speech","item":{...}}` items (`msg`, `ctl`, `missed`, `orchestrator`; `announce` and `retract` with `read` naming `attention`): a speaker reads the orchestrator's messages aloud (`hub::speech`, `twr_core::speech`); `conflict` while a speaker of the device is attached |
//! | `speech.state`      | `{playing?, queued, batch?, paused, live, voice?, rate, error?, following?}` (on the connection that attached a speaker) | `{ok: true}`: what that speaker plays, for `speech.status` |
//! | `speech.request`    | `{thread?, last? \| seq?, speaker?, attachment?}`, or `{thread?, follow, turn? \| seq?, after?, speaker?, attachment?}` (users only) | `{count, speakers, thread}`: reads the last `last` messages, or the one at `seq`, on the speakers now, as one batch; with `follow`, a turn's answer as it is written (`hub::speech`); `after`: optional sequence cutoff for answer items; `attachment`: only that registration of a speaker, `not_found` ("speaker is gone") once it is gone |
//! | `speech.control`    | `{op, value?, speaker?, attachment?}` (users only)  | `{speakers}`: stop, pause, resume, skip, live, voice or rate, sent to the speakers (`attachment` as `speech.request`'s) |
//! | `speech.status`     | - (users only)                                      | `{speakers: [{device, name, engine, since, playing?, queued, batch?, paused, live, voice?, rate, error?}], workspace, features}` (`workspace`: the id of the workspace this hub serves; `features`: `follow`, `attachment`, `follow-after`) |
//! | `usage.get`         | -                                                   | `{now, runtimes: [{runtime, account, label, plan, windows: [{window, label, used_pct, resets_at, minutes}], observed_at, age_secs, stale, source}]}` |
//! | `account.list`      | `{runtime?}` (not agents)                           | `{runtimes: {<runtime>: {shown, native, native_dir?, native_var?, accounts: [{runtime, name, native, dir, share, source, login, method, note, checked_at, removed, threads, conflict?, shared_credentials?, retained_paths?}]}}, now}`: every runtime that takes accounts (or `runtime`), the native account first (`hub::accounts`); `native_dir` (the runtime's own directory as the hub has it, `null` when none) and `native_var` (`{name, set, value?}`: its selector variable in the hub's environment) for each runtime that takes accounts; the orchestrator gets no `dir`, `native_dir`, `native_var`, `shared_credentials` nor `retained_paths` (`[{thread, path}]`: its threads given its directory by a path it is no longer configured with) |
//! | `account.add`       | `{runtime, account, dir?, share?, native?, dry_run?, after_native_name?}` (users only) | `{runtime, account, native, dir, share, source, config, existing, recorded}`: records `account.added` unless config.toml declares it or a live record says the same; `dry_run` records nothing; `after_native_name` (a named account's dry run only) answers as if the native account were named that first, that rename checked too |
//! | `account.remove`    | `{runtime, account, move_to?, force?}` (users only)  | `{runtime, account, native, dir, removed, config, threads, moved, running, message, dispatch_error?}`: records `account.removed`; refused for a config account without a record, and while threads run on it unless `move_to` or `force`; `running`: `[{thread, thread_name}]` whose runtime process still runs on the removed login (their thread objects say `runtime_account_removed` `{runtime, account, dir?}` until it stops; `dir`, the directory it was started in, for users only) |
//! | `account.status`    | `{runtime?, account?, refresh?}` (users only)        | as `account.list`, after checking the logins again with `refresh` |
//! | `request.list`      | -                                                   | `{requests: [{id, title, state: "open" \| "done" \| "open_points" \| "dropped", opened_at, closed_at, threads: [{thread, name, status}], summary, changed, checked, open, facts: [{thread, name, state, detail, review, open_risks}]}]}`: the open requests, oldest first, then the newest 20 that ended (`hub::requests`) |
//! | `request.track`     | `{request, thread?}`                                | `{request}`: thread `thread` works on it; `request` is an open request's id or title, else a new one's title |
//! | `request.close`     | `{id, outcome: "done" \| "dropped", summary, changed?, checked?, open?}` | `{request}`: how it ended; `done` is `conflict` while a linked thread works, has a message queued or waits for the user, and becomes `open_points` when anything is left (uncommitted files, commits not on the base branch, open risks, `open`) |
//! | `request.drop`      | `{id}` (users only)                                 | `{request}`: closed as `dropped`; its threads keep running |
//! | `loop.request`      | `{thread, kind, task?, setup?, scope?, overrides?: {profile?, implementer?, workers?, reviewer?, commit?, plan_check?}}` | `{status: "started", thread, thread_name, loop, settings, settings_of}` or `{status: "needs_setup", thread, thread_name, attn_id, revision, why, existing?}`: the hub alone decides which (`hub::loops`): a loop starts at once only on saved settings that still hold, without `setup`, and, for the orchestrator, with no override that differs from them (`existing`: the orchestrator's request found the thread's card open, and left it as it is); otherwise the thread's setup card is raised (again, as a new revision, when it has one open). Refused: an unknown thread (`not_found`), the orchestrator thread (`bad_request`), a remote box's thread or no git workspace (`unsupported`), a stopped, parked or deleting thread, a mode that can't edit, a loop already running (`conflict`) |
//! | `loop.setup.get`    | `{attn_id}` (users only)                             | `{attn_id, revision, thread, thread_name, setup, summary, options}`: the open setup card as last raised, read only (`not_found` when `attn_id` is no open setup card) |
//! | `loop.setup.update` | `{attn_id, revision, settings?, save_for?: "all" \| "project", scope?}` (users only) | `{attn_id, revision, setup, summary, options}`: the setup card raised again with the new values (`conflict` when `revision` is not its current one) |
//! | `loop.settings.get` | `{project?, thread?}`                                | `{settings, id, source: "project" \| "workspace" \| null, first_card, projects, presets, profiles, runtimes: [{runtime, found, login, models, efforts, subagents, accounts}], warnings, problems, box}` |
//! | `loop.settings.set` | `{project?, settings}` (users only)                  | `{id}` (`loop.settings_saved`; `bad_request` naming each setting that does not hold) |
//! | `loop.settings.reset` | `{project?}` (users only)                          | `{ok, reset}` (`loop.settings_reset`) |
//! | `loop.get`          | `{thread}` or `{id}`                                 | `{thread, thread_name, id, kind, running, state, line, last, started, phases, rounds: [{id, tier, effort, runs, findings, triage, failed?, reason?, answer_path?, usage?, files: {diffs, prompt?, answer?, log?}}], ledger, transition, controls, ended, open_risks, folder, files: {goal?, ledger?, schema?, report?}, report_path, outcome}` |
//! | `loop.list`         | -                                                   | `[{thread, thread_name, id, kind, profile, phase, round, ledger, paused, stuck, waiting_on, line}]`: the running loops |
//! | `loop.control`      | `{thread, action: "pause" \| "resume" \| "stop" \| "skip_to_verify"}` (users only, but `stop`, which the orchestrator may) | the loop: `{thread, thread_name, id, running, phase, paused, stuck, waiting_on, line, state}`, or once it ended `{thread, thread_name, id, running: false, last}` (`conflict` when it runs none, or the action does nothing now) |
//!
//! Identity: a connection is `user:<client>` (source of what it does; its
//! turns are `from: user`, whatever `thread.send` `from` says) unless its `hello` carried the
//! current orchestrator token (`TWR_ORCH_TOKEN`, made by the hub for each orchestrator
//! process): then it is the orchestrator (source `orchestrator`, turns `from: orchestrator`),
//! re-checked on every request. A wrong token, or the client name `orchestrator` without one,
//! is `unauthorized`. The orchestrator may call only `ORCHESTRATOR_METHODS`, and its
//! `attention.respond` and `thread.set_mode` go through the relay guard (`hub::orch`): refused
//! (`relay_forbidden`) when provenance fails, applied when the user's latest message is a
//! short command that asks for exactly that, and otherwise recorded as a proposal the user confirms
//! on a card (`{status: "needs_confirmation"}`, `hub::proposal`). Only a user answers a confirm
//! card.
//! A connection whose peer process is, or descends from, a process twr started for a thread on
//! this machine (a runtime of the hub's own box, worker or orchestrator, from its adapter's
//! spawn on, or an attach's reported process; matched by pid and start time), or which, or
//! any process of whose ancestry, carries the agent marker `TWR_AGENT` those processes are
//! started with, is that thread's agent (`hub::agents`),
//! decided when it connects; so is a peer whose ancestry cannot be read to the end,
//! or whose own environment, or that of an ancestor the agent could have hidden it in, cannot
//! be read, or whose credentials cannot be read or name no pid the hub can see (an agent of
//! no thread; the hub's own process, its in-process clients, excepted). An ancestor procfs
//! hides (`hidepid`) ends the ancestry like init, and without
//! `/proc` the process table is unknown, not every process gone.
//! It may call only `AGENT_METHODS`: reads, and `job.start` / `job.cancel` for its own
//! thread's jobs, only from a process twr started for that thread (or one that descends from
//! it; a marker alone is not enough), its ancestry walked again at each of them (the process
//! that opened the connection, still under the thread's live runtime or attach), and
//! `job.start` only while the thread's mode may run commands (`manual` or wider, `hub::jobs`;
//! else `relay_forbidden`). Anything else is
//! `unauthorized` ("this request comes from <name>'s agent (pid N, ...)"), and its `hello` and `hub.info` say
//! `identity: agent:<name>` and, in `why`, the same reason (which process, and what the hub
//! could not read or found), so a client that expected to be the user can say why it is not.
//! The orchestrator token is accepted only from a peer whose
//! ancestry contains the recorded process of the orchestrator runtime the token belongs to
//! (its MCP server), walked again at the `hello` and at every request after it
//! (a process of an earlier orchestrator runtime that outlived a restart is refused
//! on the connection it opened then), and only while the peer's pid still names the process
//! that opened the connection, as read when it connected; any other peer that
//! presents it, whatever its marker says, is `unauthorized`. A
//! process that both left its parent (reparented to init) and exec'd again without the marker
//! is not recognized, nor is a command a daemon of the user's that already runs (tmux, screen,
//! `systemd-run --user`, an IDE server) starts for an agent.
//! `orchestrator.use` switches the orchestrator to another runtime (and model and reasoning
//! effort: one the runtime takes, unset or `default` for its own): a new
//! orchestrator thread with a new session (no conversation moves between runtimes); the
//! current one is stopped and retired (`hub::orch`). The new one starts with a handoff turn
//! (`hub::handoff`): the previous one's own summary, asked for first unless `summary: false`
//! (the call then waits up to `wait_secs`, default 60, for a busy one to be idle, and for its
//! reply), plus the state the log shows. Only a user may call it: it is not in
//! `ORCHESTRATOR_METHODS`, and the hub refuses the orchestrator identity as well.
//! `thread.new` gets a twr-managed worktree unless `no_worktree`, or unless the project's
//! `worktree` (else `threads.worktree`) is `false` and neither `worktree` nor `base` asks for
//! one (`worktree` and `no_worktree` together are a `bad_request`).
//! `say` routes a user message with the decision ladder (see `hub::route`); `action` is
//! `send`, `respond`, `new_thread`, `delegate` or `ask` (then `attn_id` is the hub question on
//! the `hub` thread, answered with `attention.respond`; its `cancel` option drops the message),
//! or, without `seen_gseq`, `pending` for a message that tries to answer a waiting permission
//! or question (nothing routed or recorded; `items` lists the open ones with their revisions).
//! `attention.dismiss` resolves an item the hub raised (`say` question, review, error,
//! stalled) as `by: user, answer: cancel`, routing nothing; a runtime's permission or question
//! is refused (`bad_request`: answer it or stop the thread), and so is the orchestrator
//! (`relay_forbidden`).
//! The `loop.*` methods are the user's (none is in `AGENT_METHODS`), but for what the
//! orchestrator may do with loops (`ORCHESTRATOR_METHODS`: `loop.request`, which starts a loop
//! only on the user's saved settings and otherwise raises the card for the user; `loop.get`,
//! `loop.list`; `loop.control` with `stop` alone; `thread.new` with `loop`): the hub refuses it
//! the rest (`relay_forbidden`), the settings methods and the setup card's included. A loop's
//! setup card (an `attention.raised` with `ext.twr.loop_setup`, reason `review`, options `start
//! and save these settings`, `run without a loop` when it holds a task, and `cancel`) is answered with `attention.respond` by the user
//! alone (`relay_forbidden` for the orchestrator, which may not annotate it either; a
//! dismissal is a cancel), and its `change…` is `loop.setup.update` (`hub::loops`). A stuck
//! loop's item (`ext.twr.loop_stuck`, reason `error`, options `resume` and `stop`) is the
//! user's alone the same way: `resume` and `stop` control the loop with the answer, a
//! dismissal leaves it paused (`hub::loops::driver`).
//! `report.write` writes the report of a worker's finished turn (default: its last) as the
//! caller (`written_by` `orchestrator` or `user:<client>`); `gave_up` / `needs_verification`
//! raise a review unless the hub already raised one for that turn.
//! `attention.list` returns open items (`attn_id, thread, thread_name, reason, summary,
//! options, call_id, note, raised_at, event_id, revision, first_revision`) ordered like the
//! attention stack; without `all` only the ones blocking a thread (permission, question).
//! An item's `revision` is the control gseq of its latest `attention.raised` (an open item
//! raised again, e.g. a permission re-sent with new input, is a new revision; `first_revision`
//! is the raise that opened it).
//! `attach.begin` makes its connection the attach lease: the hub stops the
//! thread's runtime (refusing with `conflict` while a turn or background tasks run unless
//! `force`, which interrupts the turn and ends the tasks), waits for it to exit, appends
//! `thread.attached` and returns the runtime's interactive command (`env` values are strings to
//! set or `null` to remove). The caller runs
//! it and then calls `attach.end` on the same connection; `attach.end` from any other
//! connection is a `conflict` and changes nothing. Right after starting the command the caller
//! reports its process with `attach.child` on the same connection (`pid`, `start_time` as the
//! hub's machine reads it: on Linux clock ticks after boot, `/proc/<pid>/stat` field 22; on
//! macOS seconds since the Unix epoch, `ps`'s `lstart`; the process must carry the grant's
//! `TWR_ATTACH` marker: `bad_request` otherwise). If the lease connection closes first the hub
//! detaches (`thread.detached` `ext.twr.reason: "connection_closed"`), unless a reported
//! process still runs: then the thread stays attached until that process exits (reason
//! `attach process exited`), also across a hub restart. `unsupported` when the runtime
//! has no interactive CLI or the thread has no session yet (or its remote box has no `ssh`);
//! `box_offline` while its box's runner is not connected. A change of the thread's mode, model
//! or effort while its runtime is being stopped refuses the attach (`conflict`, "<name> changed
//! while attaching; try again"): the attach recorded is ended again (`thread.detached` reason
//! `changed_while_attaching`), since the command was made with the old settings. On a remote
//! box the runtime is quiesced through the runner and `argv` is `ssh -t <boxes.NAME.ssh> --
//! <command>` (`box` set, `cwd` null, `env` empty; see `hub::runners`).
//! While attached, `thread.send` queues and nothing is dispatched.
//! A thread object is the `ThreadView` plus `status`, `pending` (queued prompts) and `live`,
//! and while attached with a reported process `attach_process` (`{pid, orphaned}`: `orphaned`
//! once its lease connection is gone and the hub waits for the process to exit).
//! `attention.respond` takes exactly one of `answer` and `option_index` (0-based index into the
//! item's `options`, so a client can answer without the option's full text). `revision` is
//! the revision of the item the client displayed: the answer is refused (`conflict`, "the
//! question changed; look again") once the item was raised again since, since it may ask
//! something else now. Without `revision` a user's answer is accepted only while the item was
//! never raised again (its `revision` is its `first_revision`); the orchestrator's is judged by
//! the relay guard (the user's message must postdate the item's current revision). Checked
//! under the lock that records the answer.
//! `blob.get` returns at most `len` bytes (default and maximum [`BLOB_CHUNK_MAX`]) from byte
//! `offset` (default 0); `encoding` is `utf8` when the chunk is valid UTF-8, else `base64`;
//! `eof` says whether the chunk reaches the end of the blob. `offset` past `size` is a
//! `bad_request`. [`twr_core::client::Client::blob_get`] assembles whole blobs.
//! `thread.new` gives a worker thread in a git repository its own worktree on branch
//! `twr/<name>` (from `base`, default `HEAD`) unless `no_worktree`; see `hub::git`.
//! `thread.park` stops the runtime like an attach (`conflict` while attached, already parked,
//! or while a turn or background tasks run unless `force`), appends `thread.parked`, and
//! removes a clean hub-managed worktree unless `keep` (a dirty one is kept: `kept_dirty`).
//! Prompts sent to a parked thread queue (`thread.send` says `parked: true`) until
//! `thread.resume`, which recreates a missing worktree at the same path, appends
//! `thread.resumed` and dispatches the queue on the resumed session.
//! `thread.set_model` with a `runtime` other than the thread's moves the thread to it
//! (`hub::switch`): the same thread, worktree and branch, a new session of the new runtime
//! from its next turn, whose prompt carries a handoff of what the previous session did. The
//! orchestrator may only name an agent runtime or a configured preset (as for `thread.new`).
//! On the orchestrator's own thread it changes the model and effort in place (the user's call
//! only; its runtime restarts on its session when free): another runtime or account is
//! `orchestrator.use`.
//! `thread.delete` deletes nothing itself: it raises one delete card on the `hub` thread for
//! the threads it names, which only the user answers (`hub::delete`); `Delete` deletes them
//! one after another: stops the runtime, moves the worktree (also with uncommitted changes;
//! only its record when a park removed it already) and the `twr/<name>` branch to the trash
//! of the thread's box and records `thread.deleted`, after which the thread is gone from every
//! listing. `thread.land` merges nothing itself either: it checks the branches and raises one
//! land card, which only the user answers (`hub::land`); `Land`, through `attention.respond`,
//! lands them one after another and answers once that is over, with what landed and what did
//! not in the event's `ext.twr.landed`. `trash.list` lists the trash of every box (the
//! orchestrator may call it);
//! `trash.empty` purges items now and `trash.restore` puts a thread back (`hub::trash`): users
//! only, not in `ORCHESTRATOR_METHODS`, and the hub refuses the orchestrator identity as
//! well. Items are purged `[trash] keep_days` after their deletion. `box.add`,
//! `box.install`, `box.restart`, `box.projects` and `box.token` change the hub's boxes
//! (`hub::boxes`): users only too, refused to the orchestrator and to agents alike.
//! `thread.send` succeeds once the prompt is queued (`queued` is its queue row id, and `ref`
//! too: the message's ref); if dispatching it then failed, `dispatch_error` says why and the
//! prompt stays queued. `say` returns the same `ref` when it queued the message (`send`,
//! `delegate`, `new_thread`); a short command applied at once (`command`) has none.
//! `message.withdraw` takes a message back by its ref (`hub::withdraw`): still queued, it is
//! removed (`prompt.withdrawn`); its turn running and not acted yet (no tool call, request or
//! change asked of the hub), the turn is withdrawn (`turn.withdrawn`: it has no authority left)
//! and interrupted; otherwise it is refused with a `reason`. Only a user may call it. Once the
//! user took back the orchestrator's turn's message, every change the orchestrator asks for in
//! that turn (`ORCHESTRATOR_CHANGES`) is `relay_forbidden`.
//! A malformed or oversized request line gets a `bad_request` error (id 0) and the connection
//! is closed.
//! `thread.events` and `control.read` return at most `limit` (default 1000, at most 10000)
//! items and at most [`PAGE_BYTES`] of them serialized (always at least one). `more` says
//! whether items follow; `next` is the `since_seq` / `since` that continues the read (the last
//! item's seq / gseq; `last_seq` is the same for `thread.events`). Clients page until `more`
//! is false.
//! `control.subscribe` with `snapshot` (and `since` 0) acknowledges with the state a client
//! folds from every control item up to the head (`snapshot`: a
//! [`twr_core::client_state::ClientFold`], decisions and all, payloads whole) and `since` set
//! to the head: the items after it follow. A state larger than [`crate::hub::SNAPSHOT_MAX`] is
//! not sent: the ack is then the one without `snapshot` (the items from the start, compacted
//! with `compact`). An older hub refuses `snapshot` (`bad_request`). `decisions.list` reads the
//! older `decision.made` items a snapshot leaves out: `before` (exclusive; default: all)
//! pages back by gseq, `limit` defaults to 200, at most [`crate::hub::DECISIONS_MAX`], and the
//! page is cut at [`PAGE_BYTES`] too; `more` says whether older ones are left.
//! `usage.get` returns the latest usage the hub knows of each runtime's account (`hub::usage`):
//! the plan windows that have not reset, `used_pct` the share used, `stale` once the data is
//! ten minutes old. Runtimes with no data are left out.
//! `context.read` / `context.set` read and replace a project's standing context
//! (`<repo>/.twr/context.md`; `project` is a configured project or the project of a worker
//! thread; see `hub::context`). `context.set` logs `context.updated` on the `hub` thread before
//! writing the file; content over 1 MiB is a `bad_request`.
//! `thread` params accept an id, name, alias or unique prefix. `since*` are exclusive (items
//! strictly after). Subscriptions deliver the backlog from SQLite and then live items, with no
//! gaps or duplicates; they end when the hub shuts down. A connection holds at most
//! [`SUBS_PER_CONNECTION`] at once and the hub serves at most [`SUBS_MAX`], of which agents'
//! connections hold at most [`AGENT_SUBS_MAX`]: one more is a `conflict`.

use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Mutex;
use tokio::task::JoinSet;
use twr_core::event::{Answer, Event, Grade, TurnFrom};
use twr_core::proto::{
    codes, read_frame, write_frame, Request, Response, RpcError, StreamKind, BLOB_CHUNK_MAX,
    PROTOCOL_VERSION,
};
use twr_runner::reap::{self, AncestryEnd, ProcessId};

use crate::hub::{
    wait_state, AgentPeer, AgentWhy, BoxView, Caller, Hub, HubState, LoopControlParams,
    LoopRequest, LoopSettingsSet, LoopSetupGet, LoopSetupUpdate, NewThread, PeerWalk, ReadTool,
    RequestClose, SayOrigin, StartedKind, SwitchOptions, SUMMARY_WAIT_MAX,
};

/// Attach leases held by one connection: `(thread id, lease id)`.
type Leases = Vec<(String, u64)>;

/// Default and maximum page sizes for `thread.events` / `control.read`.
const DEFAULT_LIMIT: usize = 1000;
const MAX_LIMIT: usize = 10_000;

/// Most serialized bytes of events in one `thread.events` / `control.read` page, so a whole
/// response stays well under the client's `MAX_FRAME` (16 MiB) whatever the page size asked.
/// A page holds at least one event (a capped event is far smaller than this).
pub const PAGE_BYTES: usize = 8 * 1024 * 1024;

/// How long connections get to flush their subscriptions after the hub stops.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

/// Most subscriptions (`control.subscribe`, `thread.subscribe`) one connection holds at once:
/// twr's own clients hold one each. Each is a task of the hub's while it lasts.
pub const SUBS_PER_CONNECTION: usize = 16;
/// Most subscriptions the hub serves at once, every connection's together.
pub const SUBS_MAX: usize = 1024;
/// Most of [`SUBS_MAX`] the connections of threads' agents hold together, so that agents
/// opening connection after connection leave the user's clients room.
pub const AGENT_SUBS_MAX: usize = 256;

/// The subscriptions the hub serves ([`SUBS_MAX`], [`AGENT_SUBS_MAX`]).
#[derive(Default)]
struct SubCount {
    all: AtomicUsize,
    agents: AtomicUsize,
}

/// One subscription counted in [`SubCount`] while it lasts (its task holds it).
struct SubSlot {
    count: Arc<SubCount>,
    agent: bool,
}

impl SubCount {
    /// A slot for one more subscription, of a thread's agent's connection when `agent`; `None`
    /// when the hub serves as many as it takes.
    fn take(self: &Arc<Self>, agent: bool) -> Option<SubSlot> {
        if self.all.fetch_add(1, Ordering::SeqCst) >= SUBS_MAX {
            self.all.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        if agent && self.agents.fetch_add(1, Ordering::SeqCst) >= AGENT_SUBS_MAX {
            self.agents.fetch_sub(1, Ordering::SeqCst);
            self.all.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(SubSlot {
            count: Arc::clone(self),
            agent,
        })
    }
}

impl Drop for SubSlot {
    fn drop(&mut self) {
        self.count.all.fetch_sub(1, Ordering::SeqCst);
        if self.agent {
            self.count.agents.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// A slot for one more subscription on a connection that holds `held` (its ended ones
/// reaped), as a thread's agent's when `agent`: refused (`conflict`) over
/// [`SUBS_PER_CONNECTION`], or when the hub serves as many as it takes.
fn sub_slot(count: &Arc<SubCount>, held: usize, agent: bool) -> Result<SubSlot, RpcError> {
    if held >= SUBS_PER_CONNECTION {
        return Err(RpcError::new(
            codes::CONFLICT,
            format!(
                "this connection holds {held} subscriptions already, the most one may: open \
                 another connection, or end one"
            ),
        ));
    }
    count.take(agent).ok_or_else(|| {
        RpcError::new(
            codes::CONFLICT,
            "the hub serves as many subscriptions as it takes; try again later",
        )
    })
}

/// Binds the hub socket: creates its directory (mode 0700) if missing, refuses to start if
/// another hub answers on it, and removes a stale socket file.
///
/// The socket is never connectable by other users, even in a shared directory and whatever
/// the umask: it is bound inside a fresh private (0700) directory next to `path`, set to mode
/// 0600 there, and only then linked into place (a link, not a rename, so a socket another hub
/// bound in the meantime is never replaced). Those steps go by path, so a directory in which
/// another user could rename that private directory, or the socket, is refused first
/// ([`twr_core::paths::check_socket_dir`]: another user's, or one every user may write to
/// without the sticky bit; one its group may write to is only logged).
pub async fn bind(path: &Path) -> anyhow::Result<UnixListener> {
    twr_core::paths::check_socket_path(path)?;
    let dir = match path.parent().filter(|d| !d.as_os_str().is_empty()) {
        Some(d) => d.to_path_buf(),
        None => PathBuf::from("."),
    };
    if !dir.exists() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .with_context(|| format!("creating {}", dir.display()))?;
    }
    twr_core::paths::check_socket_dir(&dir)?;
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if UnixStream::connect(path).await.is_ok() {
            bail!("a hub is already listening on {}", path.display());
        }
        if !meta.file_type().is_socket() {
            bail!("{} exists and is not a socket", path.display());
        }
        tracing::info!(socket = %path.display(), "removing stale socket");
        std::fs::remove_file(path).with_context(|| format!("removing {}", path.display()))?;
    }
    let private = PrivateDir::create(&dir)?;
    let tmp = private.0.join("s");
    if tmp.as_os_str().len() > twr_core::paths::MAX_SOCKET_PATH {
        bail!(
            "the hub socket path {} is too long: the hub first binds it at {} ({} bytes; Unix \
             socket paths can be at most {} bytes). Pass a shorter one with --socket, or set \
             TWR_HOME to a shorter directory",
            path.display(),
            tmp.display(),
            tmp.as_os_str().len(),
            twr_core::paths::MAX_SOCKET_PATH
        );
    }
    let listener =
        UnixListener::bind(&tmp).with_context(|| format!("binding {}", tmp.display()))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    match std::fs::hard_link(&tmp, path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            bail!("a hub is already listening on {}", path.display());
        }
        Err(e) => {
            return Err(e).with_context(|| format!("binding {}", path.display()));
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Ok(listener)
}

/// A fresh mode-0700 directory, removed (with whatever is left in it) when dropped.
struct PrivateDir(PathBuf);

impl PrivateDir {
    fn create(parent: &Path) -> anyhow::Result<PrivateDir> {
        static N: AtomicU64 = AtomicU64::new(0);
        let pid = std::process::id();
        let mut attempts = 0;
        loop {
            // Short, so the socket path inside stays about as long as the final one.
            let n = N.fetch_add(1, Ordering::Relaxed);
            let d = parent.join(format!(".t{pid}.{n}"));
            match std::fs::DirBuilder::new().mode(0o700).create(&d) {
                Ok(()) => {
                    // The umask can only have removed bits; make sure group/other have none.
                    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700))?;
                    return Ok(PrivateDir(d));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempts < 100 => {
                    attempts += 1;
                }
                Err(e) => return Err(e).with_context(|| format!("creating {}", d.display())),
            }
        }
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.join("s"));
        let _ = std::fs::remove_dir(&self.0);
    }
}

/// The socket file this server bound, identified by (device, inode) so that shutdown never
/// removes a socket a newer hub has since bound at the same path.
struct SocketFile {
    path: PathBuf,
    id: Option<(u64, u64)>,
}

impl SocketFile {
    fn new(path: PathBuf) -> SocketFile {
        let id = std::fs::symlink_metadata(&path)
            .ok()
            .map(|m| (m.dev(), m.ino()));
        SocketFile { path, id }
    }

    /// Removes the socket file if it is still the one this server bound.
    fn remove(&mut self) {
        let Some(id) = self.id.take() else {
            return;
        };
        let current = std::fs::symlink_metadata(&self.path)
            .ok()
            .map(|m| (m.dev(), m.ino()));
        if current == Some(id) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

impl Drop for SocketFile {
    fn drop(&mut self) {
        self.remove();
    }
}

/// Serves `hub` on an already bound `listener` until shutdown (a `hub.shutdown` call,
/// [`Hub::request_shutdown`], or SIGINT/SIGTERM when `signals` is set). On the way out it
/// stops accepting and removes the socket file (if it is still ours), then runs
/// [`Hub::shutdown`] and lets subscriptions drain, and then waits for the repository changes
/// of the hub's own box still running ([`Hub::box_changes_done`], at most
/// [`twr_core::git::GIT_CHANGE_TIMEOUT`]): a connection aborted at the end of the drain does
/// not stop the change its request started, and nothing it holds is let go before it ends. Fails when the hub stopped because of a
/// fatal error ([`Hub::fatal_error`]), so the process exits non-zero.
pub async fn serve(
    hub: Hub,
    listener: UnixListener,
    socket: PathBuf,
    signals: bool,
) -> anyhow::Result<()> {
    let mut socket = SocketFile::new(socket);
    let mut state = hub.state();
    let mut conns = JoinSet::new();
    let mut n = 0u64;
    let signal = wait_for_signal(signals);
    let mut signalled = false;
    let sub_count = Arc::new(SubCount::default());
    tokio::pin!(signal);
    twr_core::trace::mark("hub: serving");
    hub.start_optional_index_builds();
    loop {
        tokio::select! {
            r = listener.accept() => match r {
                Ok((stream, _)) => {
                    n += 1;
                    conns.spawn(connection(
                        hub.clone(),
                        stream,
                        format!("cli-{n}"),
                        Arc::clone(&sub_count),
                    ));
                }
                Err(e) => tracing::warn!(error = %e, "accept failed"),
            },
            _ = &mut signal, if !signalled => {
                signalled = true;
                tracing::info!("signal received; shutting down");
                hub.request_shutdown();
            }
            _ = wait_state(&mut state, |s| *s != HubState::Running) => break,
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
        }
    }
    drop(listener);
    // Right away: a client that finds no socket may start a new hub while this one drains.
    // This hub still takes runners until it exits, and holds its data directory's lock until
    // then: a command that must reach every hub that may accept a box's runner (`twr box
    // remove`, `twr box token`) waits for that lock when it finds no socket.
    socket.remove();
    hub.socket_removed().await;
    hub.shutdown().await;
    let drained = tokio::time::timeout(DRAIN_TIMEOUT, async {
        while conns.join_next().await.is_some() {}
    })
    .await;
    if drained.is_err() {
        conns.abort_all();
    }
    // A repository change of the hub's own box (a trash move, a restore, a removal) whose
    // request went away with its connection runs on to its end: the hub exits only once it
    // is over, at most for as long as a git change may run before it is killed.
    if !hub.box_changes_done(Duration::ZERO).await {
        tracing::info!("waiting for the repository changes in progress before stopping");
        if !hub
            .box_changes_done(twr_core::git::GIT_CHANGE_TIMEOUT)
            .await
        {
            tracing::warn!(
                waited_s = twr_core::git::GIT_CHANGE_TIMEOUT.as_secs(),
                "stopping with a repository change still running; what it was changing is \
                 left part way (an incomplete trash item keeps what it moved)"
            );
        }
    }
    if let Some(e) = hub.fatal_error() {
        bail!("the hub stopped after a fatal error: {e}");
    }
    tracing::info!("hub stopped");
    Ok(())
}

async fn wait_for_signal(enabled: bool) {
    if !enabled {
        return std::future::pending().await;
    }
    use tokio::signal::unix::{signal, SignalKind};
    let (Ok(mut term), Ok(mut int)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
    ) else {
        tracing::warn!("cannot install signal handlers");
        return std::future::pending().await;
    };
    tokio::select! {
        _ = term.recv() => {}
        _ = int.recv() => {}
    }
}

type Writer = Arc<Mutex<OwnedWriteHalf>>;

async fn send<T: Serialize>(w: &Writer, msg: &T) -> std::io::Result<()> {
    let mut w = w.lock().await;
    write_frame(&mut *w, msg).await
}

/// Who a connection is: `user:<client>` unless its `hello` presented the current
/// orchestrator token, or its peer is a thread's agent.
struct Conn {
    client: String,
    upload_uid: Option<u32>,
    device: Option<twr_core::devices::Device>,
    /// The orchestrator token this connection presented; checked again on every request, with
    /// the peer's ancestry walked again ([`still_orchestrator`]), so a connection from an
    /// earlier orchestrator process loses its identity.
    token: Option<String>,
    /// The thread whose agent the connection's peer is, found when it connected
    /// ([`Hub::agent_peer`]; a connection's peer does not change). Only ever narrowed later,
    /// or replaced by a walk that shows the current orchestrator runtime ([`orchestrator_peer`]);
    /// never trusted as proof for the orchestrator token.
    agent: Option<AgentPeer>,
    /// The connection's peer process, when its pid could be read.
    peer: Option<u32>,
    /// The peer as it was read when the connection opened (pid and start time; `None` when it
    /// could not be read). The orchestrator token is only accepted, and only keeps working,
    /// while `peer` still names this process: once it is gone, its pid may
    /// name another process, and the connection may be in the hands of a process that
    /// inherited it.
    opened_by: Option<ProcessId>,
    /// This connection, among the hub's (the notification hook's `notify.looking` leases).
    id: u64,
}

/// The next connection's [`Conn::id`].
static NEXT_CONN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Conn {
    /// The agent this connection is restricted as: its peer is a thread's agent and it did not
    /// present the orchestrator token (only the orchestrator's own agent may, [`hello`]).
    fn upload_scope(&self) -> Result<String, RpcError> {
        if let Some(device) = &self.device {
            return Ok(format!("device:{}", device.id));
        }
        self.upload_uid
            .map(|uid| format!("uid:{uid}"))
            .ok_or_else(|| {
                RpcError::new(
                    codes::UNAUTHORIZED,
                    "Cannot authenticate the upload owner from socket credentials",
                )
            })
    }

    fn restricted(&self) -> Option<&AgentPeer> {
        self.agent.as_ref().filter(|_| self.token.is_none())
    }

    /// The identity `hello` and `hub.info` report: `agent:<thread name>` for a restricted
    /// connection, else the caller's source.
    fn identity(&self, caller: &Caller) -> String {
        match self.restricted() {
            Some(a) => format!("agent:{}", a.thread_name),
            None => caller.source().to_string(),
        }
    }

    /// Why a restricted connection counts as an agent's ([`AgentPeer::detail`]: the process,
    /// and what of its ancestry or environment made it one), for `hello` and `hub.info` to say
    /// next to its identity. The same words every request it is refused carries
    /// ([`agent_refused`]), so they tell an agent nothing new; a client that expected to be the
    /// user (the desktop app's companion) shows them. `None` for any other connection.
    fn why(&self) -> Option<String> {
        self.restricted().map(AgentPeer::detail)
    }

    /// The client this connection is for spoken approvals (`hub::voice`, "Sessions"): the
    /// caller's identity and the process that opened the connection; no owner for the
    /// orchestrator, a thread's agent, or a peer whose process can't be told.
    fn voice_client(&self, caller: &Caller) -> crate::VoiceClient {
        let owner = match (caller, self.restricted(), self.opened_by) {
            (Caller::User(_), None, Some(p)) => Some(crate::VoiceOwner {
                source: caller.source().to_string(),
                pid: p.pid,
                start_time: p.start_time,
            }),
            _ => None,
        };
        crate::VoiceClient {
            conn: self.id,
            owner,
        }
    }

    fn caller(&self, hub: &Hub) -> Result<Caller, RpcError> {
        match &self.token {
            None => Ok(Caller::user(self.client.clone())),
            Some(t) if hub.orchestrator_token_is(t) => Ok(Caller::Orchestrator),
            Some(_) => Err(RpcError::new(
                codes::UNAUTHORIZED,
                "the orchestrator token of this connection is no longer valid (the orchestrator \
                 was restarted); reconnect",
            )),
        }
    }
}

/// Every method the server dispatches (a test checks it against the dispatch's arms): what
/// [`AGENT_METHODS`] and [`ORCHESTRATOR_METHODS`] are subsets of, and what the boundary tests
/// try from an agent's and the orchestrator's connections.
pub const METHODS: &[&str] = &[
    "hello",
    "device.pair_begin",
    "device.pair_complete",
    "device.pair_cancel",
    "device.pair_proof",
    "device.list",
    "device.revoke",
    "say",
    "hub.info",
    "hub.glance",
    "hub.shutdown",
    "config.show",
    "config.set",
    "runner.manage",
    "runner.status",
    "runner.connect",
    "runner.recover",
    "runner.revoke",
    "runner.forget",
    "box.add",
    "box.install",
    "box.restart",
    "box.projects",
    "box.token",
    "box.agents",
    "notify.looking",
    "usage.get",
    "usage.threads",
    "account.list",
    "account.add",
    "account.remove",
    "account.status",
    "thread.pull",
    "thread.new",
    "thread.spawn",
    "thread.spawn_status",
    "thread.list",
    "thread.activity",
    "thread.get",
    "thread.send",
    "thread.upload",
    "thread.send_cancel",
    "thread.stop",
    "thread.set_mode",
    "thread.set_model",
    "thread.rename",
    "thread.delete",
    "thread.land",
    "thread.park",
    "thread.resume",
    "thread.trim",
    "thread.events",
    "thread.transcript",
    "thread.first_final",
    "conversation.search",
    "thread.event_context",
    "thread.subscribe",
    "message.withdraw",
    "message.send_now",
    "thread.compact",
    "thread.queue",
    "shell.run",
    "shell.cd",
    "suggest.next",
    "summary.thread",
    "speech.attach",
    "speech.state",
    "speech.request",
    "speech.control",
    "speech.status",
    "trash.list",
    "trash.empty",
    "trash.restore",
    "log.compact",
    "log.stats",
    "orchestrator.show",
    "orchestrator.reset",
    "orchestrator.use",
    "orchestrator.access",
    "orchestrator.watch",
    "orchestrator.unwatch",
    "orchestrator.watches",
    "request.list",
    "request.track",
    "request.close",
    "request.drop",
    "attention.list",
    "attention.respond",
    "attention.dismiss",
    "attention.annotate",
    "voice.listen",
    "voice.confirm",
    "voice.cancel",
    "voice.session",
    "voice.session_end",
    "briefing",
    "report.write",
    "attach.begin",
    "attach.child",
    "attach.end",
    "control.read",
    "control.subscribe",
    "decisions.list",
    "blob.get",
    "context.read",
    "context.set",
    "project.files",
    "project.read",
    "project.search",
    "memory.list",
    "memory.read",
    "memory.save",
    "memory.forget",
    "job.start",
    "job.cancel",
    "job.list",
    "job.log",
    "loop.request",
    "loop.setup.get",
    "loop.setup.update",
    "loop.settings.get",
    "loop.settings.set",
    "loop.settings.reset",
    "loop.get",
    "loop.report",
    "loop.list",
    "loop.control",
];

/// Methods the orchestrator's connection may call (it may not shut the hub down, attach, or
/// `say` on the user's behalf).
pub const ORCHESTRATOR_METHODS: &[&str] = &[
    "hello",
    "hub.info",
    "hub.glance",
    "box.agents",
    "config.show",
    // In a turn of the user's latest message only; most keys go on the confirm card
    // (`hub::config_set`).
    "config.set",
    "thread.new",
    "thread.spawn",
    "thread.spawn_status",
    "thread.list",
    "thread.activity",
    "usage.get",
    "usage.threads",
    // Without the accounts' directories (`hub::accounts`).
    "account.list",
    "thread.get",
    "thread.send",
    "thread.send_cancel",
    "thread.stop",
    "thread.set_mode",
    "thread.set_model",
    "thread.rename",
    "thread.delete",
    "thread.land",
    "trash.list",
    "thread.park",
    "thread.resume",
    "thread.events",
    "thread.transcript",
    "thread.first_final",
    "conversation.search",
    "thread.event_context",
    "thread.subscribe",
    "attention.list",
    "attention.respond",
    "attention.annotate",
    "control.read",
    "control.subscribe",
    "decisions.list",
    "blob.get",
    "report.write",
    "context.read",
    "context.set",
    "project.files",
    "project.read",
    "project.search",
    "memory.list",
    "memory.read",
    "memory.save",
    "memory.forget",
    "orchestrator.watch",
    "orchestrator.unwatch",
    "orchestrator.watches",
    // What the user asked for, tracked to its ending (`hub::requests`).
    "request.list",
    "request.track",
    "request.close",
    // Loops (`hub::loops`): asked for (started only on the user's saved settings, else the
    // setup card goes to the user), read, and stopped (`stop` alone).
    "loop.request",
    "loop.get",
    "loop.list",
    "loop.control",
];

/// The [`ORCHESTRATOR_METHODS`] that change something: each one marks the orchestrator's turn
/// as having acted, and is refused once the user took back that turn's message
/// ([`Hub::orchestrator_acts`]).
const ORCHESTRATOR_CHANGES: &[&str] = &[
    "config.set",
    "thread.new",
    "thread.spawn",
    "thread.send",
    "thread.send_cancel",
    "thread.stop",
    "thread.set_mode",
    "thread.set_model",
    "thread.rename",
    "thread.delete",
    "thread.land",
    "thread.park",
    "thread.resume",
    "attention.respond",
    "attention.annotate",
    "report.write",
    "context.set",
    "orchestrator.watch",
    "orchestrator.unwatch",
    "request.track",
    "request.close",
    "loop.request",
    "loop.control",
];

/// The [`ORCHESTRATOR_METHODS`] that change the orchestrator's own memory (`hub::memory`):
/// refused, like [`ORCHESTRATOR_CHANGES`], once the user took back the message of the turn they
/// come in, but they leave that message free to be taken back (a note is no change to the
/// hub's threads).
const ORCHESTRATOR_NOTES: &[&str] = &["memory.save", "memory.forget"];

/// Methods a thread's agent may call: reads, and starting and cancelling its own thread's jobs
/// (from a process twr started for the thread; starting only while the thread's mode may run
/// commands; [`agent_thread`], `hub::jobs`). It may not answer, change a mode or model, send or route a
/// prompt, stop, park, resume, create or delete threads, attach, write reports, notes or
/// context, touch the trash or the orchestrator, or stop the hub.
pub const AGENT_METHODS: &[&str] = &[
    "hello",
    // Their own thread's only (`hub::jobs`; checked in `call`).
    "job.start",
    "job.cancel",
    // Any thread's, like transcripts.
    "job.list",
    "job.log",
    "hub.info",
    "hub.glance",
    "box.agents",
    "thread.list",
    "thread.activity",
    "usage.get",
    "usage.threads",
    "thread.get",
    "thread.events",
    "thread.transcript",
    "thread.first_final",
    "conversation.search",
    "thread.event_context",
    "thread.subscribe",
    "attention.list",
    "control.read",
    "control.subscribe",
    "decisions.list",
    "blob.get",
    "context.read",
    "trash.list",
    "orchestrator.show",
];

/// The refusal of a request from a thread's agent.
fn agent_refused(agent: &AgentPeer) -> RpcError {
    RpcError::new(
        codes::UNAUTHORIZED,
        format!(
            "this request comes from {}: agents cannot answer, change modes, delete, empty or \
             restore the trash, or send prompts — only you can, from your own terminal or the \
             TUI",
            agent.detail()
        ),
    )
}

/// Which process a connection's peer is, as its credentials say ([`peer_pid`]).
#[derive(Debug, PartialEq, Eq)]
enum PeerPid {
    /// The hub's own process (its in-process clients: tests).
    Hub(u32),
    /// Another process this hub sees.
    Other(u32),
    /// None this hub can identify, and why: the credentials could not be read, or name no pid
    /// it can see (none, or 0: a process of another pid namespace).
    Unknown(String),
}

/// The pid of a connection's peer from its credentials' `cred` (`peer_cred()`'s pid, or the
/// error reading them), against the hub's own `hub_pid`.
fn peer_pid(cred: std::io::Result<Option<i32>>, hub_pid: u32) -> PeerPid {
    match cred {
        Err(e) => PeerPid::Unknown(format!("its credentials cannot be read: {e}")),
        Ok(pid) => match pid.and_then(|p| u32::try_from(p).ok()).filter(|p| *p > 0) {
            Some(pid) if pid == hub_pid => PeerPid::Hub(pid),
            Some(pid) => PeerPid::Other(pid),
            None => PeerPid::Unknown(format!("it has no pid this hub can see ({pid:?})")),
        },
    }
}

/// The peer of `stream`, which process it is and the thread whose agent it is, if any.
/// A peer whose pid cannot be read is an agent of no thread ([`AgentPeer::unidentified`],
/// logged): restricted to [`AGENT_METHODS`], and it starts no job ([`agent_thread`]).
async fn agent_of(hub: &Hub, stream: &UnixStream) -> (Option<u32>, PeerWalk) {
    let cred = stream.peer_cred().map(|c| c.pid());
    match peer_pid(cred, std::process::id()) {
        // The hub's own process (in-process clients: tests) is no agent of itself, wherever
        // it descends from: twr never has the hub connect to its own socket otherwise.
        PeerPid::Hub(pid) => {
            let mut walk = hub.agent_peer(pid).await;
            walk.agent = None;
            (Some(pid), walk)
        }
        PeerPid::Other(pid) => (Some(pid), hub.agent_peer(pid).await),
        PeerPid::Unknown(why) => {
            tracing::warn!(
                "a connection's peer is no process this hub can identify ({why}); it counts as \
                 an agent of no thread"
            );
            (
                None,
                PeerWalk {
                    process: None,
                    agent: Some(AgentPeer::unidentified()),
                },
            )
        }
    }
}

async fn connection(
    hub: Hub,
    stream: UnixStream,
    default_client: String,
    sub_count: Arc<SubCount>,
) {
    let walked = std::time::Instant::now();
    let (peer, PeerWalk { process, agent }) = agent_of(&hub, &stream).await;
    twr_core::trace::mark_with(|| {
        format!(
            "hub: connection {default_client} classified in {}us",
            walked.elapsed().as_micros()
        )
    });
    if let Some(a) = &agent {
        tracing::info!(thread = ?a.thread, peer = a.peer, why = ?a.why, "a connection from a thread's agent: it reads, and starts and cancels its own thread's jobs only");
    }
    let upload_uid = stream.peer_cred().ok().map(|credential| credential.uid());
    let (r, w) = stream.into_split();
    let mut reader = BufReader::new(r);
    let writer: Writer = Arc::new(Mutex::new(w));
    let mut conn = Conn {
        client: default_client,
        upload_uid,
        device: None,
        token: None,
        agent,
        peer,
        opened_by: process,
        id: NEXT_CONN.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
    };
    // The client it is for spoken approvals until a `hello` says otherwise (`hub::voice`).
    hub.voice_connection(
        conn.id,
        conn.voice_client(&Caller::user(conn.client.clone())).owner,
    );
    let mut subs = JoinSet::new();
    let mut state = hub.state();
    let mut leases: Leases = Vec::new();
    // The speaker this connection attached (`speech.attach`), which its `speech.state` names.
    let mut speaker: Option<u64> = None;
    let mut device_tick = tokio::time::interval(Duration::from_secs(2));
    loop {
        let frame = {
            let read = read_frame::<_, Request>(&mut reader);
            tokio::pin!(read);
            loop {
                tokio::select! {
                    _ = device_tick.tick() => {
                        if conn.device.as_ref().is_some_and(|d| twr_core::devices::Standing::of(hub.device_auth(), d).revoked()) {break None;}
                    }
                    f = &mut read => break Some(f),
                    _ = wait_state(&mut state, |s| *s == HubState::Stopped) => {
                        // A connection for calls is told why it closes (as the reply to request 0): a
                        // client that keeps one open (the TUI, the MCP server) and writes to it later
                        // reads why its call failed, and knows nothing was done. A subscription's
                        // stream ends its connection itself.
                        if subs.is_empty() {
                            let gone = RpcError::new(codes::STOPPING, "the hub is stopping");
                            let _ = send(&writer, &Response::err(0, gone)).await;
                        }
                        // Subscriptions end on their own once they have flushed. Attach leases are
                        // left for the next hub to close (`thread.detached` reason `hub_restart`).
                        while subs.join_next().await.is_some() {}
                        return;
                    }
                }
            }
        };
        let Some(frame) = frame else {
            break;
        };
        let req = match frame {
            Ok(Some(req)) => req,
            Ok(None) => break,
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                // Malformed or oversized frame: say why, then hang up (the peer is not speaking
                // the protocol, and an oversized line may be an attempt to exhaust memory).
                let resp = Response::err(0, RpcError::new(codes::BAD_REQUEST, e.to_string()));
                let _ = send(&writer, &resp).await;
                break;
            }
            Err(_) => break,
        };
        let id = req.id;
        if let Some(device) = &conn.device {
            // Judged by the records as they are now: a device revoked since is disconnected,
            // and while they can't be read nothing is known (it may have been revoked or
            // narrowed), so the request is refused, to be tried again, never granted by the
            // scopes the device had at `hello`.
            match twr_core::devices::Standing::of(hub.device_auth(), device) {
                twr_core::devices::Standing::Current => {}
                twr_core::devices::Standing::Revoked => break,
                twr_core::devices::Standing::Unknown => {
                    tracing::warn!(device = %device.id, method = %req.method, "cannot read the paired devices; refusing the device's request");
                    let _ = send(
                        &writer,
                        &Response::err(id, crate::hub::devices_unreadable()),
                    )
                    .await;
                    continue;
                }
            }
            if !device.allows_params(&req.method, &req.params)
                || matches!(
                    req.method.as_str(),
                    "device.pair_begin"
                        | "device.pair_complete"
                        | "device.pair_cancel"
                        | "device.pair_proof"
                )
            {
                let _ = send(
                    &writer,
                    &Response::err(
                        id,
                        RpcError::new(
                            codes::UNAUTHORIZED,
                            "This device is not allowed to perform this operation",
                        ),
                    ),
                )
                .await;
                continue;
            }
        }
        // A thread's agent reads, and starts and cancels its own thread's jobs (`call`).
        if let Some(agent) = conn.restricted() {
            if !AGENT_METHODS.contains(&req.method.as_str()) {
                tracing::warn!(thread = ?agent.thread, peer = agent.peer, method = %req.method, "refused a request from a thread's agent");
                let e = agent_refused(agent);
                if send(&writer, &Response::err(id, e)).await.is_err() {
                    break;
                }
                continue;
            }
        }
        // The orchestrator as it is when this request comes in, before its peer is checked
        // again (it may change meanwhile): a change it asks for is bound to it (`hub::withdraw`).
        let received = matches!(conn.caller(&hub), Ok(Caller::Orchestrator))
            .then(|| hub.orchestrator_call())
            .flatten();
        // The caller's identity for this request (`hello` sets it). The orchestrator's is
        // proven again: its peer still descends from the runtime the token belongs to.
        let caller = match conn.caller(&hub) {
            Ok(Caller::Orchestrator) if req.method != "hello" => {
                match still_orchestrator(&hub, &mut conn).await {
                    Ok(()) => Caller::Orchestrator,
                    Err(e) => {
                        if send(&writer, &Response::err(id, e)).await.is_err() {
                            break;
                        }
                        continue;
                    }
                }
            }
            Ok(c) => c,
            Err(e) if req.method != "hello" => {
                if send(&writer, &Response::err(id, e)).await.is_err() {
                    break;
                }
                continue;
            }
            Err(_) => Caller::user(conn.client.clone()),
        };
        if caller.is_orchestrator() && !ORCHESTRATOR_METHODS.contains(&req.method.as_str()) {
            let e = RpcError::new(
                codes::UNAUTHORIZED,
                format!("the orchestrator may not call {}", req.method),
            );
            if send(&writer, &Response::err(id, e)).await.is_err() {
                break;
            }
            continue;
        }
        // A change the orchestrator asks for: refused once the user took back its turn's
        // message, else that turn has acted (`hub::withdraw`).
        if caller.is_orchestrator() && ORCHESTRATOR_CHANGES.contains(&req.method.as_str()) {
            if let Err(e) = hub.orchestrator_acts(&req.method, received.as_ref()) {
                if send(&writer, &Response::err(id, e)).await.is_err() {
                    break;
                }
                continue;
            }
        }
        if caller.is_orchestrator() && ORCHESTRATOR_NOTES.contains(&req.method.as_str()) {
            if let Err(e) = hub.orchestrator_admitted(&req.method, received.as_ref()) {
                if send(&writer, &Response::err(id, e)).await.is_err() {
                    break;
                }
                continue;
            }
        }
        let client = conn.client.clone();
        // Subscriptions that ended (their stream ended or failed, or their client went) no
        // longer count against this connection's.
        while subs.try_join_next().is_some() {}
        let agent = conn.restricted().is_some();
        match req.method.as_str() {
            "control.subscribe" => {
                match sub_slot(&sub_count, subs.len(), agent)
                    .and_then(|slot| Ok((slot, control_subscribe(&hub, req.params)?)))
                {
                    Ok((slot, sub)) => {
                        subs.spawn(pump_control(writer.clone(), id, sub, slot));
                    }
                    Err(e) => {
                        let _ = send(&writer, &Response::err(id, e)).await;
                    }
                }
            }
            "thread.subscribe" => {
                match sub_slot(&sub_count, subs.len(), agent)
                    .and_then(|slot| Ok((slot, thread_subscribe(&hub, req.params)?)))
                {
                    Ok((slot, (ack, sub))) => {
                        subs.spawn(pump_thread(writer.clone(), id, ack, sub, slot));
                    }
                    Err(e) => {
                        let _ = send(&writer, &Response::err(id, e)).await;
                    }
                }
            }
            // A speaker (`hub::speech`): its items go out on this connection, and it reports
            // its state on it.
            "speech.attach" => {
                let attached = if speaker.is_some() {
                    Err(RpcError::new(
                        codes::CONFLICT,
                        "this connection has a speaker attached already",
                    ))
                } else {
                    sub_slot(&sub_count, subs.len(), agent).and_then(|slot| {
                        let p = required_params(req.params)?;
                        Ok((slot, hub.speech_attach(p, &caller)?))
                    })
                };
                match attached {
                    Ok((slot, att)) => {
                        speaker = Some(att.key());
                        subs.spawn(pump_speech(writer.clone(), id, att, slot));
                    }
                    Err(e) => {
                        let _ = send(&writer, &Response::err(id, e)).await;
                    }
                }
            }
            "speech.state" => {
                let result = match speaker {
                    Some(key) => params(req.params).and_then(|p| hub.speech_state(key, p)),
                    None => Err(RpcError::new(
                        codes::BAD_REQUEST,
                        "no speaker is attached on this connection (speech.attach first)",
                    )),
                };
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                if send(&writer, &resp).await.is_err() {
                    break;
                }
            }
            "attach.begin" => {
                let result = attach_begin(&hub, &client, req.params, &mut leases).await;
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                if send(&writer, &resp).await.is_err() {
                    break;
                }
            }
            "attach.child" => {
                let result = attach_child(&hub, req.params, &leases).await;
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                if send(&writer, &resp).await.is_err() {
                    break;
                }
            }
            "attach.end" => {
                let result = attach_end(&hub, &client, req.params, &mut leases);
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                if send(&writer, &resp).await.is_err() {
                    break;
                }
            }
            // A suggestion or summary asked for is the client's only while it waits for it:
            // its client gone (the user turned them off, or quit), the ask goes too, before
            // any model is asked, or with the CLI it started (`hub::suggest`, `hub::summary`).
            // (Dispatched by `call_async`: its own arm there is the method's.)
            method @ ("suggest.next" | "summary.thread") => {
                let result = tokio::select! {
                    r = call_async(&hub, &caller, method, req.params, None) => r,
                    () = hung_up(&mut reader) => break,
                };
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                if send(&writer, &resp).await.is_err() {
                    break;
                }
            }
            // Landing takes git, on the thread's box (`hub::land`); other answers are applied in
            // `call`.
            "attention.respond"
                if req.params["attn_id"]
                    .as_str()
                    .is_some_and(|a| hub.is_land_card(a)) =>
            {
                let result = answer_land_card(&hub, &caller, req.params).await;
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                if send(&writer, &resp).await.is_err() {
                    break;
                }
            }
            "thread.pull"
            | "thread.new"
            | "thread.park"
            | "thread.resume"
            | "thread.delete"
            | "thread.land"
            | "thread.trim"
            | "usage.threads"
            | "context.read"
            | "context.set"
            | "orchestrator.use"
            | "orchestrator.reset"
            | "orchestrator.access"
            | "trash.list"
            | "trash.empty"
            | "trash.restore"
            | "log.compact"
            | "log.stats"
            | "project.files"
            | "project.read"
            | "project.search"
            | "memory.list"
            | "memory.read"
            | "box.add"
            | "box.install"
            | "box.restart"
            | "runner.manage"
            | "runner.status"
            | "runner.connect"
            | "runner.recover"
            | "runner.revoke"
            | "runner.forget"
            | "box.projects"
            | "box.token"
            | "account.status"
            | "account.remove"
            | "thread.set_model"
            | "speech.request"
            | "speech.control"
            | "request.close"
            | "loop.request"
            | "loop.setup.update"
            | "loop.settings.get"
            | "loop.settings.set"
            | "config.set" => {
                let result =
                    call_async(&hub, &caller, &req.method, req.params, received.as_ref()).await;
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                if send(&writer, &resp).await.is_err() {
                    break;
                }
            }
            // A change to the orchestrator's memory: the orchestrator's is bound to the turn it
            // came in (`hub::memory`: the kind of turn it records, and the take-back check
            // again).
            "memory.save" | "memory.forget" => {
                let result =
                    memory_change(&hub, &caller, &req.method, req.params, received.as_ref()).await;
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                if send(&writer, &resp).await.is_err() {
                    break;
                }
            }
            "conversation.search" | "thread.event_context" => {
                let search_hub = hub.clone();
                let method = req.method.clone();
                let result = tokio::task::spawn_blocking(move || {
                    search_call(&search_hub, &method, req.params)
                })
                .await
                .unwrap_or_else(|error| Err(internal(error)));
                let response = match result {
                    Ok(value) => Response::ok(id, value),
                    Err(error) => Response::err(id, error),
                };
                if send(&writer, &response).await.is_err() {
                    break;
                }
            }
            "thread.upload" => {
                #[derive(Deserialize)]
                struct UploadParams {
                    thread: String,
                    #[serde(flatten)]
                    request: twr_core::upload::Request,
                }
                let result = match serde_json::from_value::<UploadParams>(req.params)
                    .map_err(|e| RpcError::new(codes::BAD_REQUEST, e.to_string()))
                {
                    Ok(p) => match conn.upload_scope() {
                        Ok(scope) => hub.upload(scope, &p.thread, p.request).await,
                        Err(e) => Err(e),
                    },
                    Err(e) => Err(e),
                };
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                if send(&writer, &resp).await.is_err() {
                    break;
                }
            }
            "job.start" | "job.cancel" => {
                let result = job_request(&hub, &conn, &caller, &req.method, req.params).await;
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                if send(&writer, &resp).await.is_err() {
                    break;
                }
            }
            "hello" => {
                let result = hello(&hub, &mut conn, req.params).await;
                // The client it now is, for spoken approvals' sessions (`hub::voice`).
                let now = conn.caller(&hub).ok();
                hub.voice_connection(conn.id, now.and_then(|c| conn.voice_client(&c).owner));
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                if send(&writer, &resp).await.is_err() {
                    break;
                }
            }
            // What the caller sees of the box depends on who it is (`hub::box_agents`).
            "box.agents" => {
                let result = box_agents(&hub, &conn, &caller, req.params).await;
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                if send(&writer, &resp).await.is_err() {
                    break;
                }
            }
            // Its Argon2id runs off the runtime's threads ([`pair_begin`]).
            "device.pair_begin" => {
                let result = pair_begin(&hub, req.params).await;
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                if send(&writer, &resp).await.is_err() {
                    break;
                }
            }
            "say" => {
                let result = say(&hub, &caller, &conn.voice_client(&caller), req.params).await;
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                if send(&writer, &resp).await.is_err() {
                    break;
                }
            }
            method => {
                let result = call(&hub, &mut conn, &caller, method, req.params);
                let shutdown = method == "hub.shutdown" && result.is_ok();
                let resp = match result {
                    Ok(v) => Response::ok(id, v),
                    Err(e) => Response::err(id, e),
                };
                let sent = send(&writer, &resp).await;
                if shutdown {
                    hub.request_shutdown();
                }
                if sent.is_err() {
                    break;
                }
            }
        }
    }
    subs.abort_all();
    // A TUI that said the user looks at it is gone: it says nothing any more.
    hub.set_looking(conn.id, false);
    // Its client's spoken-approval sessions end with its last connection (`hub::voice`).
    hub.voice_connection_closed(conn.id);
    // The lease connection is gone: whoever held the attach is no longer there. The attach ends
    // now, or once the interactive process it reported has exited.
    for (thread, lease) in leases {
        if let Err(e) = hub.attach_connection_closed(&thread, &conn.client, lease) {
            tracing::warn!(%thread, error = %e, "detaching after the lease connection closed failed");
        }
    }
}

/// `orchestrator.use` parameters.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct UseOrchestratorParams {
    runtime: String,
    #[serde(default)]
    model: Option<String>,
    /// Reasoning effort for the new orchestrator (`default`: the runtime's own).
    #[serde(default)]
    effort: Option<String>,
    /// Ask the previous orchestrator for a handoff summary (default true).
    #[serde(default = "yes")]
    summary: bool,
    /// How long to wait for a busy previous orchestrator (default 60, at most 600).
    #[serde(default)]
    wait_secs: Option<u64>,
    /// Only the workspace's first orchestrator: refused once it has one (`SwitchOptions::first`).
    #[serde(default)]
    first: bool,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyParams {}

fn yes() -> bool {
    true
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct AttachParams {
    thread: String,
    #[serde(default)]
    force: bool,
}

async fn attach_begin(
    hub: &Hub,
    client: &str,
    p: Value,
    leases: &mut Leases,
) -> Result<Value, RpcError> {
    let p: AttachParams = params(p)?;
    let grant = hub.attach_begin(&p.thread, p.force, client).await?;
    leases.push((grant.thread.clone(), grant.lease));
    serde_json::to_value(&grant).map_err(internal)
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct AttachChildParams {
    thread: String,
    pid: u32,
    start_time: u64,
}

/// `attach.child` records the interactive process of an attach this connection holds.
async fn attach_child(hub: &Hub, p: Value, leases: &Leases) -> Result<Value, RpcError> {
    let p: AttachChildParams = params(p)?;
    let thread = hub.resolve(&p.thread)?;
    let Some(lease) = leases.iter().find(|(t, _)| *t == thread).map(|(_, l)| *l) else {
        return Err(RpcError::new(
            codes::CONFLICT,
            format!("this connection holds no attach lease on {}", p.thread),
        ));
    };
    hub.attach_child(&thread, lease, p.pid, p.start_time)
        .await?;
    Ok(json!({ "thread": thread }))
}

/// `attach.end` ends only an attach this connection holds (the lease its `attach.begin` took on
/// the thread). Anything else is a `conflict` and changes nothing: ending another client's
/// attach would hand the session back to the headless runtime while that client's interactive
/// CLI still runs on it.
fn attach_end(hub: &Hub, client: &str, p: Value, leases: &mut Leases) -> Result<Value, RpcError> {
    let p: ThreadRef = params(p)?;
    let thread = hub.resolve(&p.thread)?;
    let Some(lease) = leases.iter().find(|(t, _)| *t == thread).map(|(_, l)| *l) else {
        return Err(RpcError::new(
            codes::CONFLICT,
            format!(
                "this connection holds no attach lease on {} (only the connection that attached \
                 can end the attach)",
                p.thread
            ),
        ));
    };
    let ended = hub.attach_end(&thread, client, lease, None);
    // The lease is over for this connection once the hub says so (ended, or not attached under
    // it any more). On an error (still starting, or `thread.detached` could not be recorded)
    // the connection keeps it: `attach.end` can be repeated, and closing the connection
    // detaches.
    if ended.is_ok() {
        leases.retain(|(t, l)| !(*t == thread && *l == lease));
    }
    if !ended? {
        return Err(RpcError::new(
            codes::CONFLICT,
            format!(
                "{} is no longer attached under this connection's lease",
                p.thread
            ),
        ));
    }
    Ok(json!({ "thread": thread, "detached": true }))
}

#[derive(Serialize)]
struct Item<'a> {
    stream: StreamKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    gseq: Option<u64>,
    event: &'a Event,
}

/// Serves control subscription `sub` (request `id`) until it ends, counted in the hub's
/// subscriptions (`_slot`) meanwhile. One with `snapshot` is acknowledged with the state at the
/// head (serialized here, outside the core lock), or, too large to send, as one without it.
/// A compacted one is acknowledged once its backlog is selected, with how many items it has
/// (`backlog`); the selection failing fails the request.
async fn pump_control(
    w: Writer,
    id: u64,
    mut sub: crate::hub::ControlSubscription,
    _slot: SubSlot,
) {
    // (First: one that does not send it falls back to the items from the start.)
    let snapshot = sub.snapshot();
    let mut ack = json!({ "since": sub.since(), "head": sub.head() });
    if let Some(snapshot) = snapshot {
        ack["snapshot"] = snapshot;
        // The code that folded it: a client of another build refuses it and asks again without
        // a snapshot (its own reducers may fold the same items otherwise).
        ack["snapshot_fold"] = json!(twr_core::client_state::FOLD);
    }
    if sub.compacted() {
        match sub.compact().await {
            Ok(backlog) => {
                ack["backlog"] = json!(backlog);
                ack["compacted"] = json!(true);
            }
            Err(e) => {
                let e = RpcError::new(codes::INTERNAL, format!("{e:#}"));
                let _ = send(&w, &Response::err(id, e)).await;
                return;
            }
        }
    }
    pump(w, id, ack, sub).await;
}

/// Serves thread subscription `sub` like [`pump_control`].
async fn pump_thread(
    w: Writer,
    id: u64,
    ack: Value,
    sub: crate::hub::ThreadSubscription,
    _slot: SubSlot,
) {
    pump(w, id, ack, sub).await;
}

/// Serves speaker `att` (request `id`) until its feed ends (the hub stopped) or the
/// connection goes (which detaches it: dropping `att` does), counted in the hub's
/// subscriptions meanwhile: its ack, then each item as `{"stream":"speech","item":{...}}`.
async fn pump_speech(w: Writer, id: u64, mut att: crate::hub::SpeechAttachment, _slot: SubSlot) {
    /// A line of the stream.
    #[derive(Serialize)]
    struct Line<'a> {
        stream: &'static str,
        item: &'a twr_core::speech::SpeechItem,
    }
    let ack = match serde_json::to_value(att.ack()) {
        Ok(v) => v,
        Err(e) => {
            let _ = send(&w, &Response::err(id, internal(e))).await;
            return;
        }
    };
    if send(&w, &Response::ok(id, ack)).await.is_err() {
        return;
    }
    while let Some(item) = att.next().await {
        let line = Line {
            stream: "speech",
            item: &item,
        };
        if send(&w, &line).await.is_err() {
            return;
        }
    }
    // End of stream: close our side so the speaker sees EOF (and attaches again).
    let _ = w.lock().await.shutdown().await;
}

/// Most bytes of items [`pump`] writes at once.
const WRITE_BATCH: usize = 64 * 1024;

/// A subscription [`pump`] serves.
trait Feed: Send {
    /// Appends the line of the next item to `buf`, waiting for it when it is still to come;
    /// `Ok(false)` once the hub has shut down.
    fn next_line(
        &mut self,
        buf: &mut Vec<u8>,
    ) -> impl std::future::Future<Output = anyhow::Result<bool>> + Send;
    /// Appends the line of the next item already in the store to `buf`; `Ok(false)` when none
    /// is, without waiting.
    fn write_stored(&mut self, buf: &mut Vec<u8>) -> anyhow::Result<bool>;
}

impl Feed for crate::hub::ControlSubscription {
    fn next_line(
        &mut self,
        buf: &mut Vec<u8>,
    ) -> impl std::future::Future<Output = anyhow::Result<bool>> + Send {
        crate::hub::ControlSubscription::next_line(self, buf)
    }
    fn write_stored(&mut self, buf: &mut Vec<u8>) -> anyhow::Result<bool> {
        crate::hub::ControlSubscription::write_stored(self, buf)
    }
}

impl Feed for crate::hub::ThreadSubscription {
    fn next_line(
        &mut self,
        buf: &mut Vec<u8>,
    ) -> impl std::future::Future<Output = anyhow::Result<bool>> + Send {
        crate::hub::ThreadSubscription::next_line(self, buf)
    }
    fn write_stored(&mut self, buf: &mut Vec<u8>) -> anyhow::Result<bool> {
        crate::hub::ThreadSubscription::write_stored(self, buf)
    }
}

/// Serves subscription `sub` (request `id`, acknowledged with `ack`) until it ends: what the
/// store holds first, in writes of up to [`WRITE_BATCH`] bytes (a replay of thousands goes out
/// in few writes, not one each, its rows written out as stored), then each live item as it
/// comes.
async fn pump<F: Feed>(w: Writer, id: u64, ack: Value, mut sub: F) {
    if send(&w, &Response::ok(id, ack)).await.is_err() {
        return;
    }
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let mut failed = None;
        while buf.len() < WRITE_BATCH {
            match sub.write_stored(&mut buf) {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        // Nothing stored left: the next item comes live.
        if buf.is_empty() && failed.is_none() {
            match sub.next_line(&mut buf).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => failed = Some(e),
            }
        }
        if !buf.is_empty() {
            let mut out = w.lock().await;
            if out.write_all(&buf).await.is_err() || out.flush().await.is_err() {
                return;
            }
        }
        if let Some(e) = failed {
            let _ = send(
                &w,
                &Response::err(id, RpcError::new(codes::INTERNAL, e.to_string())),
            )
            .await;
            break;
        }
    }
    // End of stream: close our side so the client sees EOF.
    let _ = w.lock().await.shutdown().await;
}

fn params<T: DeserializeOwned + Default>(v: Value) -> Result<T, RpcError> {
    if v.is_null() {
        return Ok(T::default());
    }
    serde_json::from_value(v).map_err(|e| RpcError::new(codes::BAD_REQUEST, e.to_string()))
}

/// [`params`] of a method whose params have fields without a default: none given is a
/// `bad_request` too.
fn required_params<T: DeserializeOwned>(v: Value) -> Result<T, RpcError> {
    serde_json::from_value(v).map_err(|e| RpcError::new(codes::BAD_REQUEST, e.to_string()))
}

/// Returns once the client closed its end of the connection (or it failed); never while it is
/// open, whatever it sent meanwhile: what came stays in `reader` for the next read.
async fn hung_up<R: tokio::io::AsyncBufRead + Unpin>(reader: &mut R) {
    use tokio::io::AsyncBufReadExt;
    match reader.fill_buf().await {
        Ok(b) if !b.is_empty() => std::future::pending().await,
        _ => {}
    }
}

/// `suggest.next`'s parameters: the thread, the turn, and what the client asks
/// ([`crate::hub::SuggestAsk`]). `models` (each runtime's model) comes from a client that knows
/// Codex answers too; `model` alone (Claude Code's), from one from before, whose user was told
/// of Anthropic only, so only Claude Code answers it; neither, Claude Code with its default.
fn suggest_params(p: Value) -> Result<(String, u64, crate::hub::SuggestAsk), RpcError> {
    #[derive(Default, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct SuggestParams {
        thread: String,
        turn: u64,
        model: Option<String>,
        models: Option<twr_core::config::SuggestModels>,
        #[serde(default)]
        retry: bool,
    }
    let p: SuggestParams = params(p)?;
    let ask = match (p.models, p.model) {
        (Some(models), _) => crate::hub::SuggestAsk {
            models,
            claude_only: false,
            retry: p.retry,
        },
        (None, model) => crate::hub::SuggestAsk {
            models: twr_core::config::SuggestModels {
                claude_code: model
                    .unwrap_or_else(|| twr_core::config::DEFAULT_SUGGEST_MODEL.to_string()),
                ..Default::default()
            },
            claude_only: true,
            retry: p.retry,
        },
    };
    Ok((p.thread, p.turn, ask))
}

/// The thread of this hub whose agent `agent` is: jobs are for it alone. Only a process twr
/// started for the thread, or one that descends from it (its runtime, an attach's CLI), proves
/// which thread it is: a marker in its environment alone (a detached process, which anyone
/// can set) does not, and an agent of no thread of this hub (another workspace's, one twr
/// cannot trace) starts none.
fn agent_thread(hub: &Hub, agent: &crate::hub::AgentPeer) -> Result<String, RpcError> {
    if !matches!(agent.why, AgentWhy::Started { .. }) {
        return Err(RpcError::new(
            codes::RELAY_FORBIDDEN,
            format!(
                "{}: jobs are started and cancelled by a thread's runtime or attached CLI (or \
                 you), from a process twr started",
                agent.summary()
            ),
        ));
    }
    agent
        .thread
        .as_deref()
        .and_then(|t| hub.thread_view(t).ok())
        .map(|v| v.id)
        .ok_or_else(|| {
            RpcError::new(
                codes::RELAY_FORBIDDEN,
                "only a thread of this hub may start jobs for itself",
            )
        })
}

/// `job.start` and `job.cancel` (`hub::jobs`). The user starts a job for any thread (`thread`
/// names it) and cancels any. A thread's agent starts and cancels its own thread's only, and
/// only while its connection's peer, walked again now ([`job_opener`]), still is, or descends
/// from, a process twr started for that thread: what it found when the connection opened is
/// not kept as that proof (the peer may have left its runtime since, or the runtime or attach
/// may have ended).
/// `memory.save` / `memory.forget` of the orchestrator, bound to the call as it was admitted.
async fn memory_change(
    hub: &Hub,
    caller: &Caller,
    method: &str,
    p: Value,
    received: Option<&crate::hub::OrchCall>,
) -> Result<Value, RpcError> {
    if method == "memory.save" {
        hub.memory_save(params(p)?, caller, received).await
    } else {
        hub.memory_forget(params(p)?, caller, received).await
    }
}

async fn job_request(
    hub: &Hub,
    conn: &Conn,
    caller: &Caller,
    method: &str,
    p: Value,
) -> Result<Value, RpcError> {
    let opener = match conn.restricted() {
        Some(agent) => Some(job_opener(hub, conn, agent).await?),
        None => None,
    };
    match method {
        "job.start" => {
            let req: crate::hub::JobStart = params(p)?;
            match opener {
                Some((own, by)) => {
                    if let Some(t) = &req.thread {
                        if hub.resolve(t)? != own {
                            return Err(RpcError::new(
                                codes::RELAY_FORBIDDEN,
                                "a thread's agent starts jobs for its own thread only",
                            ));
                        }
                    }
                    hub.start_agent_job(&own, req, caller.source(), by)
                }
                None => {
                    let thread = req.thread.clone().ok_or_else(|| {
                        RpcError::new(codes::BAD_REQUEST, "name the thread the job is for")
                    })?;
                    hub.start_job(&thread, req, caller.source())
                }
            }
        }
        "job.cancel" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct JobCancelParams {
                job: String,
            }
            let p: JobCancelParams = params(p)?;
            match opener {
                Some((own, by)) => hub.cancel_agent_job(&p.job, &own, by),
                None => hub.cancel_job(&p.job, None),
            }
        }
        other => Err(RpcError::new(
            codes::METHOD_NOT_FOUND,
            format!("unknown method {other:?}"),
        )),
    }
}

/// The thread whose jobs a thread's agent's connection (`agent`, as it was classified when the
/// connection opened) starts and cancels, and which of its processes asks: only while the
/// peer's pid still names the process that opened the connection ([`Conn::opened_by`]) and its
/// ancestry, walked again now and confirmed ([`Hub::confirm_descent`]), still reaches a
/// process twr started for that thread (its runtime, or the CLI attached to it, live; checked
/// once more under the hub's lock when the request is applied). Else `relay_forbidden`; the
/// connection still reads.
async fn job_opener(
    hub: &Hub,
    conn: &Conn,
    agent: &AgentPeer,
) -> Result<(String, crate::hub::AgentJobBy), RpcError> {
    let own = agent_thread(hub, agent)?;
    let refused = |why: &str| {
        RpcError::new(
            codes::RELAY_FORBIDDEN,
            format!(
                "{}: {why}, so it starts and cancels no job (it still reads)",
                agent.summary()
            ),
        )
    };
    let Some(peer) = conn.peer else {
        return Err(refused(
            "the process that opened this connection is not known",
        ));
    };
    let PeerWalk {
        process,
        agent: now,
    } = hub.agent_peer(peer).await;
    if conn.opened_by.is_none() || process != conn.opened_by {
        tracing::warn!(peer, opened_by = ?conn.opened_by, now = ?process, "a job request from a connection whose opener is gone refused");
        return Err(refused("the process that opened this connection is gone"));
    }
    match now {
        Some(AgentPeer {
            thread: Some(t),
            why:
                AgentWhy::Started {
                    pid,
                    start_time,
                    kind,
                    ..
                },
            ..
        }) if t == own => {
            // The walk read each process once: one that exited meanwhile may still read as
            // its old self (a zombie) while its child, the peer, has left. Walked again and
            // confirmed link by link.
            let started = ProcessId { pid, start_time };
            if !hub.confirm_descent(peer, started).await {
                tracing::warn!(peer, thread = %own, "a job request from a process whose descent from its thread's runtime or attach did not hold refused");
                return Err(refused(&format!(
                    "it no longer runs under the runtime or attached CLI twr started for {} \
                     (they ended, or it left them)",
                    agent.thread_name
                )));
            }
            let by = match kind {
                StartedKind::Runtime => crate::hub::AgentJobBy::Runtime(started),
                StartedKind::Attach => crate::hub::AgentJobBy::Attach(started),
            };
            Ok((own, by))
        }
        now => {
            tracing::warn!(peer, thread = %own, now = ?now, "a job request from a process that no longer runs under its thread's runtime or attach refused");
            Err(refused(&format!(
                "it no longer runs under the runtime or attached CLI twr started for {} \
                 (they ended, or it left them)",
                agent.thread_name
            )))
        }
    }
}

fn internal(e: impl std::fmt::Display) -> RpcError {
    RpcError::new(codes::INTERNAL, e.to_string())
}

fn limit(l: Option<usize>) -> usize {
    l.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
}

/// The first rows of `rows` that fit a `thread.events` / `control.read` page: at most `limit`,
/// and at most [`PAGE_BYTES`] serialized (but always at least one), as JSON: the page holds
/// `rows[..len]`. The flag says whether rows were left out (the page is not the end).
fn page<'a, R, T: Serialize>(
    rows: &'a [R],
    limit: usize,
    item: impl Fn(&'a R) -> T,
) -> Result<(Vec<Value>, bool), RpcError> {
    let mut out = Vec::new();
    let mut bytes = 0;
    for row in rows.iter().take(limit) {
        let it = item(row);
        // The item's size in the response (plus its separating comma).
        let size = serde_json::to_vec(&it).map_err(internal)?.len() + 1;
        if !out.is_empty() && bytes + size > PAGE_BYTES {
            return Ok((out, true));
        }
        bytes += size;
        out.push(serde_json::to_value(&it).map_err(internal)?);
    }
    let more = rows.len() > out.len();
    Ok((out, more))
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ThreadRef {
    thread: String,
}

/// `trash.empty`: items, or all of them; with `dry_run`, only which.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct TrashEmptyParams {
    #[serde(default)]
    items: Vec<String>,
    #[serde(default)]
    all: bool,
    #[serde(default)]
    dry_run: bool,
}

/// `box.add`, `box.install`: the box.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct BoxParams {
    name: String,
}

/// `trash.restore`: the item, and the name to restore it under.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct TrashRestoreParams {
    item: String,
    #[serde(rename = "as")]
    as_name: Option<String>,
}

/// `thread.delete`: `thread` or `threads`, not both.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteParams {
    thread: Option<String>,
    threads: Option<Vec<String>>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct HelloParams {
    client: String,
    device_token: Option<String>,
    /// The orchestrator token (`TWR_ORCH_TOKEN`), from the orchestrator's MCP server only.
    token: Option<String>,
    /// What the client can decode ([`PROTOCOL_VERSION`]); none from a twr before it.
    protocol: Option<u32>,
    /// A test's user token ([`twr_core::client::TEST_USER_TOKEN_ENV`]): the connection is the
    /// user's whatever its ancestry, on a hub started with the same token (tests only).
    user_token: Option<String>,
}

/// The `hello` client names of twr's own clients: the CLI, the TUI and the orchestrator's MCP
/// server. These decode events strictly, so one from before [`PROTOCOL_VERSION`] (no
/// `protocol`) is refused; another client without `protocol` is taken as it is.
const TWR_CLIENTS: [&str; 3] = ["cli", "tui", twr_mcp::CLIENT_NAME];

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SendParams {
    thread: String,
    prompt: String,
    /// Threads the prompt waits for (`hub::after`): sent once each finished its next turn.
    /// Given, it names 1 to 8 of them.
    #[serde(default)]
    after: Option<Vec<String>>,
    /// The request the prompt is for (`hub::requests`): an open one's id, or a new one's title.
    #[serde(default)]
    request: Option<String>,
    /// Accepted for compatibility and ignored: `from` follows the caller's identity.
    #[serde(default)]
    #[allow(dead_code)]
    from: TurnFrom,
}

/// `message.withdraw` and `message.send_now` parameters.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct WithdrawParams {
    thread: String,
    /// The message's ref, as `say` / `thread.send` returned it.
    #[serde(rename = "ref")]
    msg_ref: i64,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SayParams {
    message: String,
    focused: Option<String>,
    /// The control gseq the client had rendered: only items raised by then can be answered.
    seen_gseq: Option<u64>,
    /// `"orchestrator"`: hand the message to the orchestrator without routing it.
    to: Option<String>,
    /// The message is a suggested one the user took unedited (`hub::suggest`): never applied
    /// as a short command at once.
    #[serde(default)]
    suggested: bool,
    /// The message is a transcript of the user's speech (`docs/voice.md`): never applied as a
    /// short command, and one that reads as one is handed back for the user to confirm.
    #[serde(default)]
    voice: bool,
    /// With `voice`: the device opted in to spoken approvals (its own setting, off by
    /// default), and the session a proposal is bound to (`hub::voice`). Absent: no proposal.
    #[serde(default)]
    voice_confirm: Option<VoiceConfirm>,
}

/// `say` `voice_confirm`.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct VoiceConfirm {
    /// The client's spoken-approval session, as `voice.session` issued it (8-128 of
    /// `[A-Za-z0-9_-]`); `voice.confirm` must name it too.
    session: String,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetModeParams {
    thread: String,
    mode: String,
}

/// `thread.set_model` params: a missing `model` / `effort` keeps the thread's (or, on a move
/// to another runtime, is the new runtime's default).
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetModelParams {
    thread: String,
    runtime: Option<String>,
    account: Option<String>,
    #[serde(default)]
    outside_pin: bool,
    model: Option<String>,
    effort: Option<String>,
}

/// `thread.rename` params.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameParams {
    thread: String,
    name: String,
}

/// `request.track` params.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestTrackParams {
    /// An open request's id or title, or a new one's title.
    request: String,
    #[serde(default)]
    thread: Option<String>,
}

/// `request.drop` params.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestRef {
    id: String,
}

/// `orchestrator.watch` params.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct WatchParams {
    thread: String,
    note: String,
    #[serde(default)]
    repeat: bool,
}

/// `orchestrator.unwatch` params.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct UnwatchParams {
    watch: String,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectParams {
    project: String,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ContextSetParams {
    project: String,
    content: String,
    /// The `hash` of the `context.read` the new content is based on (`conflict` if the
    /// context changed since).
    #[serde(default)]
    expect_hash: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct DismissParams {
    attn_id: String,
    revision: Option<u64>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct AnnotateParams {
    attn_id: String,
    note: String,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportParams {
    thread: String,
    turn: Option<u64>,
    summary: String,
    grade: Grade,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum AnswerParam {
    Decision(String),
    Full(Answer),
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RespondParams {
    attn_id: String,
    revision: Option<u64>,
    answer: Option<AnswerParam>,
    option_index: Option<usize>,
    message: Option<String>,
}

/// The answer [`RespondParams`] give.
enum RespondWith {
    /// The item's option at this index.
    Option(usize),
    Answer(Answer),
}

impl RespondParams {
    fn with(&self) -> Result<RespondWith, RpcError> {
        let bad = |m: &str| Err(RpcError::new(codes::BAD_REQUEST, m));
        let mut answer = match (&self.answer, self.option_index) {
            (Some(_), Some(_)) => return bad("give either answer or option_index, not both"),
            (None, Some(i)) => return Ok(RespondWith::Option(i)),
            (Some(AnswerParam::Decision(d)), None) => Answer::new(d.clone()),
            (Some(AnswerParam::Full(a)), None) => a.clone(),
            (None, None) => return bad("answer or option_index is required"),
        };
        if self.message.is_some() {
            answer.message = self.message.clone();
        }
        if answer.decision.is_empty() {
            return bad("answer is empty");
        }
        Ok(RespondWith::Answer(answer))
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct AttentionListParams {
    #[serde(default)]
    all: bool,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventsParams {
    thread: String,
    #[serde(default)]
    since_seq: u64,
    limit: Option<usize>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlParams {
    #[serde(default)]
    since: u64,
    limit: Option<usize>,
}

/// `control.subscribe`'s parameters. An older hub refuses `compact` and `snapshot`
/// (`bad_request`): a client asks again without them.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubscribeParams {
    #[serde(default)]
    since: u64,
    /// Accepted, as it always was (it was `control.read`'s), and unused.
    #[allow(dead_code)]
    limit: Option<usize>,
    /// Compact the stored backlog ([`twr_core::compact`]).
    #[serde(default)]
    compact: bool,
    /// Begin with the state at the head instead of the items up to it (`since` 0 only).
    #[serde(default)]
    snapshot: bool,
}

/// `decisions.list`'s parameters.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionsParams {
    /// Only items before this control position (default: all).
    before: Option<u64>,
    /// At most this many (default [`DECISIONS_LIMIT`], at most [`crate::hub::DECISIONS_MAX`]).
    limit: Option<usize>,
}

/// How many `decision.made` items `decisions.list` returns by default.
const DECISIONS_LIMIT: usize = 200;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct BlobParams {
    #[serde(rename = "ref")]
    blob_ref: String,
    #[serde(default)]
    offset: u64,
    len: Option<usize>,
}

/// Client names become `user:<client>` sources; keep them short and printable.
fn valid_client(c: &str) -> bool {
    !c.is_empty()
        && c.len() <= 64
        && c.chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ParkParams {
    thread: String,
    #[serde(default)]
    keep: bool,
    #[serde(default)]
    force: bool,
}

/// `attention.respond` to a land card: `Land` answers once its threads landed or were refused
/// ([`Hub::respond_land_card`]).
async fn answer_land_card(hub: &Hub, caller: &Caller, p: Value) -> Result<Value, RpcError> {
    let p: RespondParams = params(p)?;
    let ev = match p.with()? {
        RespondWith::Option(i) => {
            hub.respond_land_card_option(&p.attn_id, i, p.revision, caller)
                .await?
        }
        RespondWith::Answer(a) => {
            hub.respond_land_card(&p.attn_id, a, p.revision, caller)
                .await?
        }
    };
    serde_json::to_value(ev).map_err(internal)
}

/// Methods that wait on git or on a runtime's exit. The orchestrator's `thread.new` and
/// `thread.set_model` are bound to the call as admitted (`received`, [`Hub::orchestrator_acts`]):
/// checked again after what they wait on.
async fn call_async(
    hub: &Hub,
    caller: &Caller,
    method: &str,
    p: Value,
    received: Option<&crate::hub::OrchCall>,
) -> Result<Value, RpcError> {
    match method {
        "runner.manage" => hub.runner_control(method, p, caller).await,
        "runner.status" => hub.runner_control(method, p, caller).await,
        "runner.connect" => hub.runner_control(method, p, caller).await,
        "runner.recover" => hub.runner_control(method, p, caller).await,
        "runner.revoke" => hub.runner_control(method, p, caller).await,
        "runner.forget" => hub.runner_control(method, p, caller).await,
        // Committed files of a project on the hub's box (`hub::project_read`).
        "project.files" => hub.project_read(ReadTool::Files, params(p)?, caller).await,
        "project.read" => hub.project_read(ReadTool::Read, params(p)?, caller).await,
        "project.search" => hub.project_read(ReadTool::Search, params(p)?, caller).await,
        "thread.pull" => {
            let p: ThreadRef = params(p)?;
            hub.thread_pull(&p.thread, caller).await
        }
        "thread.new" => {
            let p: NewThread = params(p)?;
            hub.new_thread_bound(p, caller, received).await
        }
        "thread.park" => {
            let p: ParkParams = params(p)?;
            let out = hub.park_thread(&p.thread, p.keep, p.force, caller).await?;
            serde_json::to_value(out).map_err(internal)
        }
        "thread.resume" => {
            let p: ThreadRef = params(p)?;
            let out = hub.resume_thread(&p.thread, caller).await?;
            serde_json::to_value(out).map_err(internal)
        }
        // The linked worktrees are read again first (`hub::requests`).
        "request.close" => {
            let p: RequestClose = params(p)?;
            hub.close_request(p, caller).await
        }
        // Review loops (`hub::loops`): git and the hub's agent probe are awaited.
        "loop.request" => {
            let p: LoopRequest = required_params(p)?;
            hub.loop_request(p, caller).await
        }
        "loop.setup.update" => {
            let p: LoopSetupUpdate = required_params(p)?;
            hub.loop_setup_update(p, caller).await
        }
        "loop.settings.get" => hub.loop_settings_get(params(p)?).await,
        "loop.settings.set" => {
            let p: LoopSettingsSet = required_params(p)?;
            hub.loop_settings_set(p, caller).await
        }
        "thread.trim" => {
            let p: ThreadRef = params(p)?;
            hub.trim_thread(&p.thread, caller).await
        }
        "suggest.next" => {
            let (thread, turn, ask) = suggest_params(p)?;
            hub.suggest_ask(&thread, turn, &ask, caller).await
        }
        "summary.thread" => {
            let p: twr_core::proto::SummaryThreadParams = params(p)?;
            hub.summary_thread(&p, caller).await
        }
        // Sent to the speakers attached, each in its turn (`hub::speech`).
        "speech.request" => {
            let p: twr_core::speech::SpeechReadParams = params(p)?;
            let out = hub.speech_read(&p, caller).await?;
            serde_json::to_value(out).map_err(internal)
        }
        "speech.control" => {
            let p: twr_core::speech::SpeechControlParams = required_params(p)?;
            let out = hub.speech_control(&p, caller).await?;
            serde_json::to_value(out).map_err(internal)
        }
        "usage.threads" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct UsageThreadsParams {
                since: Option<chrono::DateTime<chrono::Utc>>,
                #[serde(default)]
                by: crate::hub::SpentBy,
            }
            let p: UsageThreadsParams = params(p)?;
            hub.usage_threads(p.since, p.by).await.map_err(internal)
        }
        // Checks the worktree and branch on the thread's box, then raises the delete card.
        "thread.delete" => {
            let p: DeleteParams = params(p)?;
            let threads = match (p.thread, p.threads) {
                (Some(t), None) => vec![t],
                (None, Some(ts)) if !ts.is_empty() => ts,
                (None, Some(_)) => {
                    return Err(RpcError::new(
                        codes::BAD_REQUEST,
                        "threads is empty: name at least one thread",
                    ))
                }
                _ => {
                    return Err(RpcError::new(
                        codes::BAD_REQUEST,
                        "give either thread or threads",
                    ))
                }
            };
            hub.delete_threads(&threads, caller).await
        }
        // Checks the branch on the thread's box, then raises the land card (`hub::land`).
        "thread.land" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct LandParams {
                threads: Vec<String>,
            }
            let p: LandParams = required_params(p)?;
            hub.land_threads(&p.threads, caller).await
        }
        // Each box lists, purges and restores its own trash.
        "trash.list" => hub.trash_list().await,
        "trash.empty" => {
            let p: TrashEmptyParams = params(p)?;
            if p.dry_run {
                hub.trash_empty_preview(&p.items, p.all, caller).await
            } else {
                hub.trash_empty(&p.items, p.all, caller).await
            }
        }
        "trash.restore" => {
            let p: TrashRestoreParams = params(p)?;
            hub.trash_restore(&p.item, p.as_name.as_deref(), caller)
                .await
        }
        // A compaction of the log now (`hub::prune`).
        "log.compact" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct LogCompactParams {
                #[serde(default)]
                vacuum: bool,
                #[serde(default)]
                drop_checkpoints: bool,
            }
            let p: LogCompactParams = params(p)?;
            hub.log_compact(p.vacuum, p.drop_checkpoints, caller).await
        }
        "log.stats" => hub.log_stats(caller).await,
        // Reads config.toml and boxes.toml again (`hub::boxes`).
        "box.add" => {
            let p: BoxParams = params(p)?;
            hub.box_add(&p.name, caller).await
        }
        // Reads the box's `build` from them again.
        "box.install" => {
            let p: BoxParams = params(p)?;
            hub.box_install(&p.name, caller).await
        }
        "box.restart" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct BoxRestartParams {
                #[serde(rename = "box")]
                box_name: String,
            }
            let p: BoxRestartParams = params(p)?;
            hub.box_restart(&p.box_name, caller)
        }
        // Reads the box's projects from them again.
        "box.projects" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct BoxProjectsParams {
                #[serde(rename = "box")]
                box_name: String,
            }
            let p: BoxProjectsParams = params(p)?;
            hub.box_projects(&p.box_name, caller).await
        }
        // Reads the box's token from them again.
        "box.token" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct BoxTokenParams {
                #[serde(rename = "box")]
                box_name: String,
            }
            let p: BoxTokenParams = params(p)?;
            hub.box_token(&p.box_name, caller).await
        }
        "context.read" => {
            let p: ProjectParams = params(p)?;
            hub.context_read(&p.project).await
        }
        // The orchestrator's memory (`hub::memory`).
        "memory.list" => {
            let _: EmptyParams = params(p)?;
            hub.memory_list(caller).await
        }
        "memory.read" => hub.memory_read(params(p)?, caller).await,
        "memory.save" => hub.memory_save(params(p)?, caller, None).await,
        "memory.forget" => hub.memory_forget(params(p)?, caller, None).await,
        // Checks the logins again first with `refresh` (`hub::accounts`).
        "account.status" => hub.account_status(params(p)?, caller).await,
        // A move looks the thread's project up first when its log does not say it, as git
        // has it (`hub::thread_account`).
        "account.remove" => hub.account_remove(params(p)?, caller).await,
        // The file is read and written off the async threads (`hub::config_set`).
        "config.set" => {
            let p: crate::hub::config_set::ConfigSetParams = params(p)?;
            hub.config_set_bound(&p.key, p.value, caller, received)
                .await
        }
        "thread.set_model" => {
            let p: SetModelParams = params(p)?;
            let req = crate::hub::ModelRequest {
                runtime: p.runtime.as_deref(),
                account: p.account.as_deref(),
                outside_pin: p.outside_pin,
                model: p.model.as_deref(),
                effort: p.effort.as_deref(),
            };
            hub.set_thread_model_bound(&p.thread, req, caller, received)
                .await
        }
        "context.set" => {
            let p: ContextSetParams = params(p)?;
            hub.context_set(&p.project, &p.content, p.expect_hash.as_deref(), caller)
                .await
        }
        "orchestrator.reset" => {
            let _: EmptyParams = params(p)?;
            hub.reset_orchestrator(caller).await
        }
        // Reads or sets the orchestrator's access level (`hub::orch_access`).
        "orchestrator.access" => {
            let p: crate::hub::orch_access::AccessParams = params(p)?;
            hub.orchestrator_access(p.access.as_deref(), caller).await
        }
        // Waits for the previous orchestrator's handoff summary (`hub::handoff`).
        "orchestrator.use" => {
            let p: UseOrchestratorParams = params(p)?;
            let mut opts = SwitchOptions {
                summary: p.summary,
                effort: p.effort,
                first: p.first,
                ..SwitchOptions::default()
            };
            if let Some(w) = p.wait_secs {
                if w > SUMMARY_WAIT_MAX.as_secs() {
                    return Err(RpcError::new(
                        codes::BAD_REQUEST,
                        format!("wait_secs is over {}", SUMMARY_WAIT_MAX.as_secs()),
                    ));
                }
                opts.wait = Duration::from_secs(w);
            }
            hub.use_orchestrator(&p.runtime, p.model.as_deref(), opts, caller)
                .await
        }
        other => Err(RpcError::new(
            codes::METHOD_NOT_FOUND,
            format!("unknown method {other:?}"),
        )),
    }
}

async fn say(
    hub: &Hub,
    caller: &Caller,
    client: &crate::VoiceClient,
    p: Value,
) -> Result<Value, RpcError> {
    let p: SayParams = params(p)?;
    // A suggestion goes to the orchestrator only, where `say` keeps it from acting as a
    // command; routed, an `@thread yes` in it would answer as the user.
    if p.suggested && p.to.as_deref() != Some("orchestrator") {
        return Err(RpcError::new(
            codes::BAD_REQUEST,
            "a suggested message goes to the orchestrator only (`to: \"orchestrator\"`)",
        ));
    }
    // A transcript, routed, could answer a request (`@api yes`) on a misheard word.
    if p.voice && p.to.as_deref() != Some("orchestrator") {
        return Err(RpcError::new(
            codes::BAD_REQUEST,
            "a spoken message goes to the orchestrator only (`to: \"orchestrator\"`)",
        ));
    }
    if p.voice && p.suggested {
        return Err(RpcError::new(
            codes::BAD_REQUEST,
            "a message is either suggested or spoken, not both",
        ));
    }
    if p.voice_confirm.is_some() && !p.voice {
        return Err(RpcError::new(
            codes::BAD_REQUEST,
            "voice_confirm is for a spoken message (`voice: true`) only",
        ));
    }
    if p.voice {
        return hub.say_spoken(
            &p.message,
            p.seen_gseq,
            caller,
            p.voice_confirm.as_ref().map(|v| v.session.as_str()),
            client,
        );
    }
    let origin = if p.suggested {
        SayOrigin::Suggested
    } else {
        SayOrigin::Typed
    };
    match p.to.as_deref() {
        None => {
            hub.say_seen(&p.message, p.focused.as_deref(), p.seen_gseq, caller)
                .await
        }
        Some("orchestrator") => hub.say_to_orchestrator_as(&p.message, p.seen_gseq, caller, origin),
        Some(other) => Err(RpcError::new(
            codes::BAD_REQUEST,
            format!("say `to` can only be \"orchestrator\" (not {other:?}); omit it to route"),
        )),
    }
}

/// How long `hello` waits before it walks the ancestry of a peer that presented the
/// orchestrator token again, when the first walk did not show the orchestrator's runtime
/// (its MCP server may have connected before the hub knew the runtime's process).
const TOKEN_REWALK_DELAY: Duration = Duration::from_millis(200);

/// `hello`: names the connection and, with the current orchestrator token, makes it the
/// orchestrator. A wrong token, the reserved name `orchestrator` without one, or a token-less
/// `hello` on a connection that presented a token (no downgrade to a user client) is refused
/// (`unauthorized`, logged) and leaves the connection as it was. So is the token from a peer
/// that is not, and does not descend from, the process of the orchestrator runtime the token
/// belongs to as the hub recorded it, walked again now ([`orchestrator_peer`];
/// its second walk may restrict a connection that counted as the user):
/// a process of an earlier orchestrator runtime is refused on the connection it opened then.
/// A twr client older than the hub ([`PROTOCOL_VERSION`], [`TWR_CLIENTS`]) is refused
/// (`unsupported`) and told to update.
async fn hello(hub: &Hub, conn: &mut Conn, p: Value) -> Result<Value, RpcError> {
    let p: HelloParams = params(p)?;
    if !valid_client(&p.client) {
        return Err(RpcError::new(
            codes::BAD_REQUEST,
            "client must be 1-64 of [A-Za-z0-9._-]",
        ));
    }
    // A twr older than the hub would stop reading its streams at the first event it cannot
    // decode, with an error that does not say why: it is told to update instead.
    let outdated = match p.protocol {
        Some(v) => v < PROTOCOL_VERSION,
        None => TWR_CLIENTS.contains(&p.client.as_str()),
    };
    if outdated {
        tracing::warn!(client = %p.client, protocol = ?p.protocol, "hello from a twr older than the hub refused");
        return Err(RpcError::new(
            codes::UNSUPPORTED,
            format!(
                "this twr is older than the hub (protocol {}, the hub's is {PROTOCOL_VERSION}): \
                 update it to the hub's twr {} ({}) and start it again",
                p.protocol.unwrap_or(0),
                twr_core::version(),
                crate::hub::to_hub_version()
            ),
        ));
    }
    // The token reaches the orchestrator's MCP server through a 0600 file and its environment,
    // which another thread's agent (the same OS user) can read: only a process of the
    // orchestrator's runtime (its MCP server) may present it. A process of another thread's
    // runtime or attach, or of an earlier runtime of the orchestrator's thread (it outlived a
    // restart), is refused at once.
    // Trusted only on a hub started with it; elsewhere it is no token at all.
    if p.user_token
        .as_deref()
        .is_some_and(|t| hub.test_user_token_is(t))
    {
        conn.agent = None;
    }
    if let Some(token) = p.device_token {
        if conn.restricted().is_some() || conn.token.is_some() || p.token.is_some() {
            return Err(RpcError::new(
                codes::UNAUTHORIZED,
                "A device token cannot widen this connection's identity",
            ));
        }
        let device = hub
            .device_auth()
            .and_then(|a| a.authenticate(&token))
            .map_err(|_| crate::hub::devices_unreadable())?
            .ok_or_else(|| RpcError::new(codes::UNAUTHORIZED, "Unauthorized device"))?;
        conn.client = format!("device:{}", device.id);
        conn.device = Some(device);
        return Ok(
            json!({"client":conn.client,"identity":format!("user:{}",conn.client),"workspace":hub.workspace(),"workspace_name":hub.workspace_name(),"hub_session":hub.session()}),
        );
    }
    if conn.device.is_some() {
        return Err(RpcError::new(
            codes::UNAUTHORIZED,
            "A device connection cannot become a local user",
        ));
    }
    if let Some(token) = &p.token {
        let orchestrator = hub.orchestrator_token_runtime(token);
        let orchestrator_thread = hub.orchestrator_thread();
        let other_agent = conn.agent.as_ref().filter(|a| match &a.why {
            AgentWhy::Started { kind, .. } => match &orchestrator {
                Some(rt) => !a.descends_from_runtime(rt),
                // A stale or wrong token is refused as such below, unless another thread's
                // process presents it.
                None => {
                    *kind != StartedKind::Runtime
                        || orchestrator_thread.is_none()
                        || a.thread != orchestrator_thread
                }
            },
            _ => false,
        });
        if let Some(a) = other_agent {
            tracing::warn!(client = %p.client, thread = ?a.thread, peer = a.peer, "hello with the orchestrator token from another thread's agent refused");
            return Err(RpcError::new(
                codes::UNAUTHORIZED,
                format!(
                    "this connection comes from {}: only the orchestrator's own MCP server may \
                     present the orchestrator token",
                    a.summary()
                ),
            ));
        }
    }
    match p.token {
        Some(token) => {
            if !hub.orchestrator_token_is(&token) {
                tracing::warn!(client = %p.client, "hello with a wrong or stale orchestrator token refused");
                return Err(RpcError::new(
                    codes::UNAUTHORIZED,
                    "not the current orchestrator token",
                ));
            }
            if !orchestrator_peer(hub, conn, &token).await {
                let who = match (&conn.agent, conn.peer) {
                    (Some(a), _) => a.summary(),
                    (None, Some(pid)) => format!("pid {pid}"),
                    (None, None) => "a process this hub cannot see".to_string(),
                };
                tracing::warn!(client = %p.client, peer = ?conn.peer, agent = ?conn.agent, "hello with the orchestrator token from a process that does not descend from the orchestrator's runtime refused");
                return Err(RpcError::new(
                    codes::UNAUTHORIZED,
                    format!(
                        "this connection comes from {who}, which is neither the orchestrator's \
                         runtime nor a process it started: only the orchestrator's own MCP \
                         server may present the orchestrator token"
                    ),
                ));
            }
            conn.client = p.client;
            conn.token = Some(token);
            Ok(
                json!({ "client": conn.client, "identity": "orchestrator", "workspace": hub.workspace(), "workspace_name": hub.workspace_name(), "hub_session": hub.session() }),
            )
        }
        // Once a connection presented a token it stays the orchestrator's (or nobody's, when
        // the token went stale): a token-less `hello` would make it a user client.
        None if conn.token.is_some() => {
            tracing::warn!(client = %p.client, "hello without a token on an orchestrator connection refused");
            Err(RpcError::new(
                codes::UNAUTHORIZED,
                "this connection authenticated as the orchestrator; it cannot become a user \
                 client",
            ))
        }
        None if p.client == twr_mcp::CLIENT_NAME => {
            tracing::warn!("hello as {:?} without a token refused", p.client);
            Err(RpcError::new(
                codes::UNAUTHORIZED,
                "the client name \"orchestrator\" needs the orchestrator token",
            ))
        }
        None => {
            conn.client = p.client;
            conn.token = None;
            let identity = conn.identity(&Caller::user(conn.client.clone()));
            let mut out = json!({
                "client": conn.client,
                "identity": identity,
                "workspace": hub.workspace(),
                "workspace_name": hub.workspace_name(),
                "hub_session": hub.session(),
            });
            if let Some(why) = conn.why() {
                out["why"] = json!(why);
            }
            Ok(out)
        }
    }
}

/// Whether the peer of `conn`, its ancestry walked now, is or descends from the process of
/// the orchestrator runtime `token` currently belongs to, as the hub recorded it (pid and start
/// time, or the pid its adapter reported starting, of that runtime's generation;
/// [`AgentPeer::descends_from_runtime`]): the only proof the orchestrator token is accepted
/// with. The walk is fresh each time: a classification made when
/// the connection opened may name a runtime of the orchestrator's thread that has since been
/// replaced, and a process of it that outlived it does not descend from the current one.
/// Classification only restricts: a marker naming the orchestrator's thread, an ancestry that
/// could not be read, or no classification at all (the peer counts as the user) is no proof.
/// When the walk does not show the runtime, the ancestry is walked once more after
/// [`TOKEN_REWALK_DELAY`] (its MCP server may have connected before the hub knew the runtime's
/// process); a walk that shows the runtime replaces the connection's classification, and so
/// does the last one when the connection had none (a peer that counted as the user is then
/// restricted as what it is). Before anything, the peer's pid must still name the process that
/// opened the connection ([`Conn::opened_by`]): a connection whose opener is
/// gone (in the hands of a process that inherited it, the pid maybe reused) never presents the
/// token, and is restricted as a process twr cannot trace when it had no classification.
async fn orchestrator_peer(hub: &Hub, conn: &mut Conn, token: &str) -> bool {
    if conn.agent.is_none() && hub.orchestrator_token_unverified() {
        return opener_unchanged(conn).await;
    }
    let Some(peer) = conn.peer else {
        return false;
    };
    for walk in 0..2 {
        if walk > 0 {
            tokio::time::sleep(TOKEN_REWALK_DELAY).await;
        }
        match token_runtime_walk(hub, conn, peer, token).await {
            TokenWalk::Shows(a) => {
                conn.agent = a;
                return true;
            }
            TokenWalk::OpenerGone => {
                conn.agent
                    .get_or_insert_with(|| AgentPeer::untraced(peer, AncestryEnd::Gone));
                return false;
            }
            TokenWalk::Not(a) => {
                if walk > 0 && conn.agent.is_none() {
                    if let Some(a) = a {
                        tracing::info!(thread = ?a.thread, peer = a.peer, why = ?a.why, "a connection from a thread's agent, found on a second walk: it reads, and starts and cancels its own thread's jobs only");
                        conn.agent = Some(a);
                    }
                }
            }
        }
    }
    false
}

/// What a walk of a connection's peer for the orchestrator token found ([`token_runtime_walk`]).
enum TokenWalk {
    /// The peer is, or descends from, the process of the runtime the token belongs to: what
    /// the peer is.
    Shows(Option<AgentPeer>),
    /// It is not: what the peer is.
    Not(Option<AgentPeer>),
    /// The process that opened the connection is gone: the pid names another process, or none
    /// ([`Conn::opened_by`]).
    OpenerGone,
}

/// What the peer `peer` of `conn` is, its ancestry walked now ([`Hub::agent_peer`]), and
/// whether that shows the process of the orchestrator runtime `token` belongs to once the walk
/// is done (a token that went stale meanwhile shows nothing). The walk's own read of the peer
/// must be the process that opened the connection, same pid and start time
/// ([`Conn::opened_by`]), else what it found is another process's ancestry
/// ([`TokenWalk::OpenerGone`]).
async fn token_runtime_walk(hub: &Hub, conn: &Conn, peer: u32, token: &str) -> TokenWalk {
    let PeerWalk { process, agent } = hub.agent_peer(peer).await;
    if conn.opened_by.is_none() || process != conn.opened_by {
        tracing::warn!(peer, opened_by = ?conn.opened_by, now = ?process, "the process that opened a connection presenting the orchestrator token is gone");
        return TokenWalk::OpenerGone;
    }
    let shows = match (&agent, hub.orchestrator_token_runtime(token)) {
        (Some(a), Some(rt)) => a.descends_from_runtime(&rt),
        _ => false,
    };
    if shows {
        TokenWalk::Shows(agent)
    } else {
        TokenWalk::Not(agent)
    }
}

/// Whether the peer of `conn` still is the process that opened it ([`Conn::opened_by`]), read
/// now (where no walk is made: [`HubOptions::orchestrator_token_unverified`]).
///
/// [`HubOptions::orchestrator_token_unverified`]: crate::HubOptions::orchestrator_token_unverified
async fn opener_unchanged(conn: &Conn) -> bool {
    let (Some(peer), Some(opened_by)) = (conn.peer, conn.opened_by) else {
        return false;
    };
    let now = tokio::task::spawn_blocking(move || reap::process_start_time(peer))
        .await
        .ok()
        .flatten();
    let same = now == Some(opened_by.start_time);
    if !same {
        tracing::warn!(
            peer,
            ?opened_by,
            ?now,
            "the process that opened a connection presenting the orchestrator token is gone"
        );
    }
    same
}

/// The per-request proof of an orchestrator connection (its token is current): its peer's
/// ancestry, walked again now, still shows the process of the runtime that token belongs to.
/// Else the request is refused (`unauthorized`) and the connection stays as it is: never the
/// user's, and restricted as what the walk found when it had no classification.
async fn still_orchestrator(hub: &Hub, conn: &mut Conn) -> Result<(), RpcError> {
    if conn.agent.is_none() && hub.orchestrator_token_unverified() {
        if opener_unchanged(conn).await {
            return Ok(());
        }
        return Err(no_longer_orchestrator());
    }
    let (Some(peer), Some(token)) = (conn.peer, conn.token.as_deref()) else {
        return Err(no_longer_orchestrator());
    };
    let a = match token_runtime_walk(hub, conn, peer, token).await {
        TokenWalk::Shows(_) => return Ok(()),
        TokenWalk::OpenerGone => Some(AgentPeer::untraced(peer, AncestryEnd::Gone)),
        TokenWalk::Not(a) => a,
    };
    tracing::warn!(peer, agent = ?a, "a request on an orchestrator connection whose peer no longer descends from the orchestrator's runtime refused");
    if conn.agent.is_none() {
        conn.agent = a;
    }
    Err(no_longer_orchestrator())
}

/// The refusal of a request on an orchestrator connection whose peer no longer descends from
/// the orchestrator's current runtime, or is no longer the process that opened it.
fn no_longer_orchestrator() -> RpcError {
    RpcError::new(
        codes::UNAUTHORIZED,
        "this connection no longer comes from the orchestrator's current runtime (it was \
         restarted, or the process that opened this connection is gone): only its own MCP \
         server may act as the orchestrator",
    )
}

/// How much of the boxes `caller` on `conn` sees: everything for a user, a box's state and
/// agents for the orchestrator and a thread's agent (`hub::box_agents`).
fn box_view(conn: &Conn, caller: &Caller) -> BoxView {
    if caller.is_orchestrator() || conn.restricted().is_some() {
        BoxView::Limited
    } else {
        BoxView::Full
    }
}

/// Takes the directory out of thread object `t`'s `runtime_account_removed` (a caller that
/// sees no account directories: [`box_view`]).
fn hide_removed_login_dir(t: &mut Value) {
    if let Some(on) = t
        .get_mut("runtime_account_removed")
        .and_then(Value::as_object_mut)
    {
        on.remove("dir");
    }
}

/// `box.agents {box, refresh?}` for `caller` on `conn` (`refresh`: users only).
async fn box_agents(hub: &Hub, conn: &Conn, caller: &Caller, p: Value) -> Result<Value, RpcError> {
    #[derive(Default, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct BoxAgentsParams {
        #[serde(rename = "box")]
        box_name: String,
        #[serde(default)]
        refresh: bool,
    }
    let p: BoxAgentsParams = params(p)?;
    hub.box_agents(&p.box_name, p.refresh, box_view(conn, caller))
        .await
}

fn search_call(hub: &Hub, method: &str, p: Value) -> Result<Value, RpcError> {
    match method {
        "conversation.search" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct SearchParams {
                query: String,
                thread: Option<String>,
                before: Option<String>,
                limit: Option<usize>,
            }
            let p: SearchParams = params(p)?;
            hub.conversation_search(
                &p.query,
                p.thread.as_deref(),
                p.before.as_deref(),
                p.limit.unwrap_or(30),
            )
        }
        "thread.event_context" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct ContextParams {
                thread: String,
                event_id: String,
                before: Option<usize>,
                after: Option<usize>,
                query: Option<String>,
            }
            let p: ContextParams = params(p)?;
            hub.thread_event_context_matching(
                &p.thread,
                &p.event_id,
                p.before.unwrap_or(12),
                p.after.unwrap_or(12),
                p.query.as_deref(),
            )
        }
        _ => unreachable!("search method dispatch"),
    }
}

/// `device.pair_begin`: a new invitation (`twr_core::devices::Auth::begin`), whose proof key
/// Argon2id derives, off the runtime's threads.
async fn pair_begin(hub: &Hub, p: Value) -> Result<Value, RpcError> {
    let auth = hub
        .device_auth()
        .map_err(|e| RpcError::new(codes::BAD_REQUEST, e.to_string()))?;
    let scopes: Vec<String> = p
        .get("scopes")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| RpcError::new(codes::BAD_REQUEST, e.to_string()))?
        .unwrap_or_else(|| vec!["read".into(), "operate".into()]);
    let code = tokio::task::spawn_blocking(move || auth.begin(scopes))
        .await
        .map_err(|e| RpcError::new(codes::INTERNAL, e.to_string()))?
        .map_err(|e| RpcError::new(codes::BAD_REQUEST, e.to_string()))?;
    Ok(json!({"code":code,"expires_in":twr_core::devices::PAIRING_SECONDS}))
}

fn call(
    hub: &Hub,
    conn: &mut Conn,
    caller: &Caller,
    method: &str,
    p: Value,
) -> Result<Value, RpcError> {
    let client = conn.client.clone();
    match method {
        // The gateway's typed-pairing proof (docs/design/phone-pairing.md): for the pin it
        // serves, the phone's nonce and its own id, from the open invitation's proof key.
        "device.pair_proof" => {
            use twr_core::phone_pairing::{b64url_decode, b64url_encode, decode_pin, NONCE_LEN};
            let bad = |what: &str| RpcError::new(codes::BAD_REQUEST, what.to_string());
            let nonce = p["nonce"]
                .as_str()
                .and_then(|n| b64url_decode(n).ok())
                .filter(|n| n.len() == NONCE_LEN)
                .ok_or_else(|| bad("a nonce is 32 bytes, base64url"))?;
            let pin = p["pin"]
                .as_str()
                .and_then(|pin| decode_pin(pin).ok())
                .ok_or_else(|| bad("a pin is 32 bytes, base64url"))?;
            let gateway_id = p["gateway_id"]
                .as_str()
                .filter(|id| {
                    id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
                })
                .ok_or_else(|| bad("a gateway id is a UUID"))?;
            let proof = hub
                .device_auth()
                .and_then(|auth| auth.proof(&pin, &nonce, gateway_id))
                .map_err(|e| RpcError::new(codes::BAD_REQUEST, e.to_string()))?
                .ok_or_else(|| RpcError::new(codes::NOT_FOUND, "no pairing invitation is open"))?;
            Ok(json!({"proof":b64url_encode(&proof)}))
        }
        "device.pair_cancel" => {
            let cancelled = hub
                .device_auth()
                .and_then(|auth| auth.cancel_pairing(p["code"].as_str().unwrap_or("")))
                .map_err(|e| RpcError::new(codes::BAD_REQUEST, e.to_string()))?;
            Ok(json!({"cancelled":cancelled}))
        }
        "device.pair_complete" => {
            let auth = hub
                .device_auth()
                .map_err(|e| RpcError::new(codes::BAD_REQUEST, e.to_string()))?;
            let (device, token) = auth
                .pair(
                    p["code"].as_str().unwrap_or(""),
                    p["name"].as_str().unwrap_or(""),
                )
                .map_err(|e| RpcError::new(codes::UNAUTHORIZED, e.to_string()))?;
            tracing::info!(device=%device.id,name=%device.name,"Mobile device paired");
            Ok(json!({"id":device.id,"name":device.name,"scopes":device.scopes,"token":token}))
        }
        "device.list" => hub
            .device_auth()
            .and_then(|a| a.devices())
            .map_err(|e| RpcError::new(codes::BAD_REQUEST, e.to_string())),
        "device.revoke" => {
            hub.device_auth()
                .and_then(|a| a.revoke(p["id"].as_str().unwrap_or("")))
                .map_err(|e| RpcError::new(codes::BAD_REQUEST, e.to_string()))?;
            Ok(json!({"ok":true}))
        }
        "hub.info" => {
            // The orchestrator and agents see less of the boxes (`hub::box_agents`).
            let mut info = hub.info_for(box_view(conn, caller));
            info["client"] = json!(client);
            info["identity"] = json!(conn.identity(caller));
            if let Some(why) = conn.why() {
                info["why"] = json!(why);
            }
            Ok(info)
        }
        "hub.shutdown" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct ShutdownParams {
                #[serde(default)]
                if_idle: bool,
            }
            let p: ShutdownParams = if p.is_null() {
                ShutdownParams::default()
            } else {
                params(p)?
            };
            if p.if_idle {
                hub.shutdown_if_idle()?;
            }
            Ok(json!({ "ok": true, "if_idle": p.if_idle }))
        }
        "config.show" => Ok(hub.config_show()),
        "thread.spawn" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct SpawnParams {
                operation_id: String,
                request: NewThread,
                prompt: Option<String>,
            }
            let p: SpawnParams = params(p)?;
            hub.begin_spawn(&p.operation_id, p.request, p.prompt, caller)
        }
        "thread.spawn_status" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct StatusParams {
                operation_id: String,
            }
            let p: StatusParams = params(p)?;
            hub.spawn_status(&p.operation_id, caller)
        }
        // A removed login's directory (`runtime_account_removed.dir`) is the user's only, as
        // the accounts' directories are.
        "thread.list" => {
            let mut threads = hub.list_threads();
            if box_view(conn, caller) != BoxView::Full {
                threads.iter_mut().for_each(hide_removed_login_dir);
            }
            Ok(Value::Array(threads))
        }
        "speech.status" => {
            let _: EmptyParams = params(p)?;
            let mut v = serde_json::to_value(hub.speech_status(caller)?).map_err(internal)?;
            // What this hub's `speech.*` can do beyond the first version: a client asks for a
            // follow only of one that says `follow`.
            v["features"] = serde_json::json!(twr_core::speech::FEATURES);
            Ok(v)
        }
        "thread.activity" => Ok(hub.thread_activity()),
        "hub.glance" => hub.glance(),
        "usage.get" => Ok(hub.usage()),
        // The accounts (`hub::accounts`): the orchestrator sees no directories.
        "account.list" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct AccountListParams {
                runtime: Option<String>,
            }
            let p: AccountListParams = params(p)?;
            let full = box_view(conn, caller) == BoxView::Full;
            hub.account_list(p.runtime.as_deref(), full)
        }
        "account.add" => hub.account_add(params(p)?, caller),
        // A user's TUI: whether the user looks at it, so the notification hook keeps quiet
        // meanwhile (`hub::hook`).
        "notify.looking" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct LookingParams {
                looking: bool,
            }
            let p: LookingParams = params(p)?;
            hub.set_looking(conn.id, p.looking);
            Ok(json!({ "ok": true }))
        }
        // Jobs (`hub::jobs`): `job.start` and `job.cancel` are `job_request`'s.
        "job.list" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct JobListParams {
                thread: Option<String>,
            }
            let p: JobListParams = params(p)?;
            hub.list_jobs(p.thread.as_deref())
        }
        "job.log" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct JobLogParams {
                job: String,
                lines: Option<usize>,
            }
            let p: JobLogParams = params(p)?;
            hub.job_log(&p.job, p.lines)
        }
        "thread.get" => {
            let p: ThreadRef = params(p)?;
            let mut t = hub.get_thread(&p.thread)?;
            if box_view(conn, caller) != BoxView::Full {
                hide_removed_login_dir(&mut t);
            }
            Ok(t)
        }
        "thread.send" => {
            let p: SendParams = params(p)?;
            if let Some(r) = &p.request {
                hub.check_request(r, &p.thread)?;
            }
            let mut out = match &p.after {
                Some(after) => hub.send_after_by(&p.thread, &p.prompt, after, caller)?,
                None => serde_json::to_value(hub.send_by(&p.thread, &p.prompt, caller)?)
                    .map_err(internal)?,
            };
            if let Some(r) = &p.request {
                // The prompt went out: a request that can't take it is said, not an error.
                match hub.track_request(r, Some(&p.thread), caller) {
                    Ok(v) => out["request"] = v["request"]["id"].clone(),
                    Err(e) => out["request_error"] = Value::String(e.message),
                }
            }
            Ok(out)
        }
        "thread.send_cancel" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct CancelParams {
                id: String,
            }
            let p: CancelParams = params(p)?;
            hub.cancel_send_after(&p.id)
        }
        "thread.stop" => {
            let p: ThreadRef = params(p)?;
            hub.stop_thread_by(&p.thread, caller)
        }
        "message.withdraw" => {
            let p: WithdrawParams = params(p)?;
            hub.withdraw_message(&p.thread, p.msg_ref, caller)
        }
        "message.send_now" => {
            let p: WithdrawParams = params(p)?;
            hub.send_now(&p.thread, p.msg_ref, caller)
        }
        "thread.compact" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct CompactParams {
                thread: String,
                #[serde(default)]
                offers: Option<String>,
            }
            let p: CompactParams = params(p)?;
            match p.offers.as_deref() {
                Some(offers) => hub.compact_offers(&p.thread, offers, caller),
                None => hub.compact_thread(&p.thread, caller),
            }
        }
        "thread.queue" => {
            let p: ThreadRef = params(p)?;
            hub.thread_queue(&p.thread, caller)
        }
        "shell.run" => {
            let p: crate::hub::ShellRun = params(p)?;
            hub.shell_run(p, caller)
        }
        "shell.cd" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct ShellCdParams {
                #[serde(default)]
                cwd: Option<String>,
                #[serde(default)]
                dir: Option<String>,
            }
            let p: ShellCdParams = params(p)?;
            hub.shell_cd(p.cwd.as_deref(), p.dir.as_deref(), caller)
        }
        "thread.set_mode" => {
            let p: SetModeParams = params(p)?;
            hub.set_mode(&p.thread, &p.mode, caller)
        }
        "thread.rename" => {
            let p: RenameParams = params(p)?;
            hub.rename_thread(&p.thread, &p.name, caller)
        }
        "orchestrator.show" => Ok(hub.orchestrator_info()),
        "orchestrator.watch" => {
            let p: WatchParams = params(p)?;
            hub.watch_thread(&p.thread, &p.note, p.repeat, caller)
        }
        "orchestrator.unwatch" => {
            let p: UnwatchParams = params(p)?;
            hub.unwatch(&p.watch, caller)
        }
        "orchestrator.watches" => Ok(hub.watches()),
        "request.list" => Ok(hub.requests()),
        "request.track" => {
            let p: RequestTrackParams = params(p)?;
            hub.track_request(&p.request, p.thread.as_deref(), caller)
        }
        "request.drop" => {
            let p: RequestRef = params(p)?;
            hub.drop_request(&p.id, caller)
        }
        "loop.setup.get" => {
            let p: LoopSetupGet = required_params(p)?;
            hub.loop_setup_get(p, caller)
        }
        "loop.settings.reset" => hub.loop_settings_reset(params(p)?, caller),
        "loop.get" => hub.loop_get(params(p)?),
        "loop.report" => hub.loop_report(params(p)?),
        "loop.list" => Ok(hub.loop_list()),
        "loop.control" => {
            let p: LoopControlParams = required_params(p)?;
            hub.loop_control(p, caller)
        }
        "attention.list" => {
            let p: AttentionListParams = params(p)?;
            Ok(Value::Array(hub.attention_list(p.all)))
        }
        // A spoken approval's session, listening, confirm phrase, or cancel: the user's only,
        // bound to the client (`hub::voice`).
        "voice.session" => hub.voice_session(caller, &conn.voice_client(caller)),
        "voice.listen" => hub.voice_listen(params(p)?, caller, &conn.voice_client(caller)),
        "voice.confirm" => hub.voice_confirm(params(p)?, caller, &conn.voice_client(caller)),
        "voice.cancel" => hub.voice_cancel(params(p)?, caller, &conn.voice_client(caller)),
        "voice.session_end" => {
            hub.voice_session_end(params(p)?, caller, &conn.voice_client(caller))
        }
        // Composed by the hub from its state; nothing recorded (`hub::briefing`).
        "briefing" => hub.briefing(params(p)?),
        "attention.respond" => {
            let p: RespondParams = params(p)?;
            match p.with()? {
                RespondWith::Option(i) => {
                    hub.respond_option_relay(&p.attn_id, i, p.message, p.revision, caller)?
                }
                RespondWith::Answer(a) => hub.respond_relay(&p.attn_id, a, p.revision, caller)?,
            }
            .into_json()
        }
        "attention.dismiss" => {
            let p: DismissParams = params(p)?;
            let ev = hub.attention_dismiss(&p.attn_id, p.revision, caller)?;
            serde_json::to_value(ev).map_err(internal)
        }
        "attention.annotate" => {
            let p: AnnotateParams = params(p)?;
            let ev = hub.annotate(&p.attn_id, &p.note, caller)?;
            serde_json::to_value(ev).map_err(internal)
        }
        "report.write" => {
            let p: ReportParams = params(p)?;
            hub.write_report(&p.thread, p.turn, &p.summary, p.grade, caller)
        }
        "thread.events" => {
            let p: EventsParams = params(p)?;
            let limit = limit(p.limit);
            // One extra row tells whether more follow.
            let (thread, events) = hub.thread_events(&p.thread, p.since_seq, limit + 1)?;
            let (page, more) = page(&events, limit, |e| e)?;
            let next = page
                .len()
                .checked_sub(1)
                .map_or(p.since_seq, |i| events[i].seq);
            Ok(json!({
                "thread": thread,
                "events": page,
                "last_seq": next,
                "next": next,
                "more": more,
            }))
        }
        "conversation.search" | "thread.event_context" => search_call(hub, method, p),
        "thread.transcript" => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct TranscriptParams {
                thread: String,
                since_seq: Option<u64>,
                turn: Option<u64>,
                limit: Option<usize>,
            }
            let p: TranscriptParams = params(p)?;
            let limit = p.limit.unwrap_or(500).clamp(1, 500);
            let (thread, since, turn, events) =
                hub.transcript_events(&p.thread, p.since_seq, p.turn, limit + 1)?;
            let (page, more) = page(&events, limit, |e| e)?;
            let next = page.last().map_or(since, |_| events[page.len() - 1].seq);
            let phased_turns =
                hub.transcript_phased_turns(&thread, &events[..page.len()], p.turn)?;
            Ok(
                json!({ "thread": thread, "events": page, "since_seq": since,
                "last_seq": next, "next": next, "turn": turn, "more": more, "phased_turns": phased_turns }),
            )
        }
        "thread.first_final" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct FirstFinalParams {
                thread: String,
                turn: u64,
                item: String,
            }
            let p: FirstFinalParams = required_params(p)?;
            Ok(json!({ "seq": hub.thread_first_final(&p.thread, p.turn, &p.item)? }))
        }
        "control.read" => {
            let p: ControlParams = params(p)?;
            let limit = limit(p.limit);
            let (items, head) = hub.control_read(p.since, limit + 1).map_err(internal)?;
            let (page, more) = page(&items, limit, |(g, ev)| Item {
                stream: StreamKind::Control,
                gseq: Some(*g),
                event: ev,
            })?;
            let next = page.len().checked_sub(1).map_or(p.since, |i| items[i].0);
            Ok(json!({ "items": page, "head": head, "next": next, "more": more }))
        }
        "decisions.list" => {
            let p: DecisionsParams = params(p)?;
            let limit = p
                .limit
                .unwrap_or(DECISIONS_LIMIT)
                .clamp(1, crate::hub::DECISIONS_MAX);
            let before = p.before.unwrap_or(u64::MAX);
            let (items, older) = hub.decisions_list(before, limit).map_err(internal)?;
            let (page, cut) = page(&items, limit, |(g, ev)| json!({ "gseq": g, "event": ev }))?;
            Ok(json!({ "items": page, "more": older || cut }))
        }
        "blob.get" => {
            let p: BlobParams = params(p)?;
            let len = p.len.unwrap_or(BLOB_CHUNK_MAX).clamp(1, BLOB_CHUNK_MAX);
            let Some((size, bytes)) = hub
                .blob_chunk(&p.blob_ref, p.offset, len)
                .map_err(internal)?
            else {
                return Err(RpcError::new(
                    codes::NOT_FOUND,
                    format!("no blob {}", p.blob_ref),
                ));
            };
            if p.offset > size {
                return Err(RpcError::new(
                    codes::BAD_REQUEST,
                    format!(
                        "offset {} is past the end of the blob ({size} bytes)",
                        p.offset
                    ),
                ));
            }
            let eof = p.offset + bytes.len() as u64 >= size;
            let (encoding, data) = match String::from_utf8(bytes) {
                Ok(text) => ("utf8", text),
                Err(e) => ("base64", twr_core::b64::encode(e.as_bytes())),
            };
            Ok(json!({
                "ref": p.blob_ref,
                "size": size,
                "offset": p.offset,
                "encoding": encoding,
                "data": data,
                "eof": eof,
            }))
        }
        other => Err(RpcError::new(
            codes::METHOD_NOT_FOUND,
            format!("unknown method {other:?}"),
        )),
    }
}

/// `control.subscribe`: the subscription (which knows the `since` it starts after).
fn control_subscribe(hub: &Hub, p: Value) -> Result<crate::hub::ControlSubscription, RpcError> {
    let p: SubscribeParams = params(p)?;
    hub.subscribe_control_snapshot(p.since, p.compact, p.snapshot)
}

fn thread_subscribe(
    hub: &Hub,
    p: Value,
) -> Result<(Value, crate::hub::ThreadSubscription), RpcError> {
    let p: EventsParams = params(p)?;
    let sub = hub.subscribe_thread(&p.thread, p.since_seq)?;
    let ack = json!({ "thread": sub.thread(), "since_seq": p.since_seq, "head": sub.head() });
    Ok((ack, sub))
}

#[cfg(test)]
mod suggest_params_tests {
    use super::*;

    /// A client from before `models` (`model` alone) gets Claude Code only; one that sends
    /// `models`, either runtime; `retry` passes through; anything else is refused.
    #[test]
    fn old_clients_get_claude_code_only() {
        let (thread, turn, ask) =
            suggest_params(serde_json::json!({"thread": "api", "turn": 3, "model": "haiku"}))
                .unwrap();
        assert_eq!((thread.as_str(), turn), ("api", 3));
        assert!(ask.claude_only && !ask.retry);
        assert_eq!(ask.models.claude_code, "haiku");
        let (_, _, ask) = suggest_params(serde_json::json!({"thread": "api", "turn": 3})).unwrap();
        assert!(ask.claude_only);
        assert_eq!(ask.models.claude_code, "claude-haiku-5-5");
        let (_, _, ask) = suggest_params(serde_json::json!({"thread": "api", "turn": 3,
            "models": {"claude-code": "claude-haiku-5-5", "codex": "gpt-6-luna"}, "retry": true}))
        .unwrap();
        assert!(!ask.claude_only && ask.retry);
        assert_eq!(ask.models.codex, "gpt-6-luna");
        let (_, _, ask) = suggest_params(serde_json::json!({"thread": "api", "turn": 3,
            "models": {"codex": "gpt-5.6-luna"}}))
        .unwrap();
        assert_eq!(ask.models.claude_code, "claude-haiku-5-5");
        assert_eq!(ask.models.codex, "gpt-5.6-luna");
        for bad in [
            serde_json::json!({"thread": "api", "turn": 3, "models": {"grok": "x"}}),
            serde_json::json!({"thread": "api", "turn": 3, "runtime": "codex"}),
        ] {
            assert!(suggest_params(bad).is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HubOptions;
    use twr_core::config::Config;

    /// A subscription of `stored` items in the store, then `live` ones (each a wait), then the
    /// hub's end; or an error after `fail_after` items.
    struct FakeFeed {
        next: u64,
        stored: u64,
        live: u64,
        fail_after: Option<u64>,
    }

    impl FakeFeed {
        fn take(&mut self) -> anyhow::Result<Option<Arc<Event>>> {
            if self.fail_after == Some(self.next) {
                anyhow::bail!("the store failed");
            }
            self.next += 1;
            let body = twr_core::event::EventBody::AgentText(twr_core::event::AgentText {
                text: format!("event {} {}", self.next, "x".repeat(200)),
                ..Default::default()
            });
            Ok(Some(Arc::new(Event::new(
                "t1",
                self.next,
                None,
                twr_core::event::Source::Hub,
                body,
            ))))
        }
    }

    impl Feed for FakeFeed {
        async fn next_line(&mut self, buf: &mut Vec<u8>) -> anyhow::Result<bool> {
            if self.next >= self.stored + self.live {
                return Ok(false);
            }
            if self.next >= self.stored {
                tokio::task::yield_now().await;
            }
            let ev = self.take()?.unwrap();
            crate::hub::stream_line(buf, None, &ev)?;
            Ok(true)
        }
        fn write_stored(&mut self, buf: &mut Vec<u8>) -> anyhow::Result<bool> {
            if self.next >= self.stored {
                return Ok(false);
            }
            let ev = self.take()?.unwrap();
            crate::hub::stream_line(buf, None, &ev)?;
            Ok(true)
        }
    }

    /// What `feed` pumps: the lines read on the other end, up to its EOF.
    async fn pumped(feed: FakeFeed) -> Vec<Value> {
        use tokio::io::AsyncBufReadExt;
        let (a, b) = UnixStream::pair().unwrap();
        let (_r, w) = a.into_split();
        let task = tokio::spawn(pump(Arc::new(Mutex::new(w)), 5, json!({"head": 0}), feed));
        let mut lines = BufReader::new(b).lines();
        let mut out = Vec::new();
        while let Some(line) = lines.next_line().await.unwrap() {
            out.push(serde_json::from_str(&line).unwrap());
        }
        task.await.unwrap();
        out
    }

    /// A replay goes out in writes of many items, and every item arrives, once and in order,
    /// whatever the batches: the stored ones, then the live ones, then the end of the stream.
    /// A store that fails mid-replay sends what came before it, then the error, then ends.
    #[tokio::test]
    async fn a_pumped_replay_arrives_whole_and_in_order() {
        let out = pumped(FakeFeed {
            next: 0,
            stored: 3000,
            live: 5,
            fail_after: None,
        })
        .await;
        assert_eq!(out[0], json!({"id": 5, "result": {"head": 0}}));
        let seqs: Vec<u64> = out[1..]
            .iter()
            .map(|l| l["event"]["seq"].as_u64().unwrap())
            .collect();
        assert_eq!(seqs, (1..=3005).collect::<Vec<_>>());

        let out = pumped(FakeFeed {
            next: 0,
            stored: 3000,
            live: 0,
            fail_after: Some(1234),
        })
        .await;
        assert_eq!(out.len(), 1 + 1234 + 1);
        assert_eq!(out[1234]["event"]["seq"], 1234);
        assert_eq!(out[1235]["id"], 5);
        assert!(out[1235]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("the store failed"));
    }

    /// How long recording events takes with clients streaming them: [`APPENDS`] appends (half
    /// `agent.text`, half `task.updated`, which is also a control item) through the single
    /// writer, with [`SUBSCRIBERS`] control and as many thread subscriptions pumped to sockets
    /// whose other ends read every line. Reports the time spent appending (all of it under the
    /// core lock) and until every subscriber had every line. Run in release mode:
    ///
    /// ```sh
    /// cargo test --release -p twr-hub --lib -- --ignored --nocapture fan_out_bench
    /// ```
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore]
    async fn fan_out_bench() {
        use tokio::io::AsyncBufReadExt;
        const APPENDS: u64 = 5000;
        const SUBSCRIBERS: usize = 8;
        let dir = tempfile::tempdir().unwrap();
        let mut opts = HubOptions::new(dir.path().join("twr.db"), Config::default());
        // Room for the whole run: this measures the work, not catching up after a lag.
        opts.broadcast_capacity = 2 * APPENDS as usize;
        let hub = Hub::open(opts).await.unwrap();
        let created = hub
            .append(
                "t1",
                None,
                twr_core::event::Source::Hub,
                twr_core::event::EventBody::ThreadCreated(twr_core::event::ThreadCreated {
                    name: "bench".into(),
                    ..Default::default()
                }),
                None,
            )
            .unwrap();
        let mut readers = Vec::new();
        for i in 0..2 * SUBSCRIBERS {
            let (a, b) = UnixStream::pair().unwrap();
            let (_r, w) = a.into_split();
            let w = Arc::new(Mutex::new(w));
            // Thread subscriptions see every event; control ones, the `task.updated` half.
            let want = if i < SUBSCRIBERS {
                let sub = hub.subscribe_control(hub.control_read(0, 0).unwrap().1);
                tokio::spawn(pump(w, 1, json!({}), sub));
                APPENDS / 2
            } else {
                let sub = hub.subscribe_thread("t1", created.seq).unwrap();
                tokio::spawn(pump(w, 1, json!({}), sub));
                APPENDS
            };
            readers.push(tokio::spawn(async move {
                let mut lines = BufReader::new(b).lines();
                // The ack, then the items.
                lines.next_line().await.unwrap();
                for _ in 0..want {
                    lines.next_line().await.unwrap().unwrap();
                }
                drop(_r);
            }));
        }
        /// The CPU time this process used so far (user and system, every thread).
        fn cpu() -> std::time::Duration {
            let mut u: libc::rusage = unsafe { std::mem::zeroed() };
            unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
            let t = |tv: libc::timeval| {
                std::time::Duration::from_micros(tv.tv_sec as u64 * 1_000_000 + tv.tv_usec as u64)
            };
            t(u.ru_utime) + t(u.ru_stime)
        }
        let started = std::time::Instant::now();
        let cpu_started = cpu();
        let mut appending = std::time::Duration::ZERO;
        for i in 0..APPENDS {
            let body = if i % 2 == 0 {
                twr_core::event::EventBody::AgentText(twr_core::event::AgentText {
                    text: format!("Looking at step {i}: {}", "x".repeat(300)),
                    ..Default::default()
                })
            } else {
                twr_core::event::EventBody::TaskUpdated(twr_core::event::TaskUpdated {
                    task_id: format!("task-{}", i / 20),
                    running: true,
                    description: "cargo test --workspace".into(),
                    ..Default::default()
                })
            };
            let t = std::time::Instant::now();
            hub.append("t1", Some(1), twr_core::event::Source::Hub, body, None)
                .unwrap();
            appending += t.elapsed();
            if i % 64 == 0 {
                tokio::task::yield_now().await;
            }
        }
        for r in readers {
            r.await.unwrap();
        }
        let total = started.elapsed();
        let cpu_used = cpu() - cpu_started;
        eprintln!(
            "{APPENDS} appends, {SUBSCRIBERS}+{SUBSCRIBERS} subscribers: appending {:.1} ms \
             ({:.1} us each, under the core lock), every line delivered after {:.1} ms, \
             {:.1} ms of CPU in all",
            appending.as_secs_f64() * 1e3,
            appending.as_secs_f64() * 1e6 / APPENDS as f64,
            total.as_secs_f64() * 1e3,
            cpu_used.as_secs_f64() * 1e3,
        );
    }

    /// A connection from this test process that presented `token`, opened by this process
    /// started at `start_time` as the hub read it (`None`: it could not be read).
    fn conn(start_time: Option<u64>) -> Conn {
        let me = std::process::id();
        Conn {
            client: "c".into(),
            upload_uid: Some(unsafe { libc::geteuid() }),
            device: None,
            token: Some("t".into()),
            agent: None,
            peer: Some(me),
            opened_by: start_time.map(|start_time| ProcessId {
                pid: me,
                start_time,
            }),
            id: 0,
        }
    }

    #[test]
    fn upload_identity_uses_peer_credentials_instead_of_client_hello_names() {
        let mut first = conn(None);
        first.client = "desktop".into();
        let mut second = conn(None);
        second.client = "different-client".into();
        assert_eq!(
            first.upload_scope().unwrap(),
            second.upload_scope().unwrap()
        );
        second.upload_uid = first.upload_uid.map(|id| id + 1);
        assert_ne!(
            first.upload_scope().unwrap(),
            second.upload_scope().unwrap()
        );
        second.upload_uid = None;
        assert!(second.upload_scope().is_err());
    }

    #[tokio::test]
    async fn device_identity_is_scoped_revocable_and_cannot_widen_an_agent() {
        let dir = tempfile::tempdir().unwrap();
        let mut options = HubOptions::new(dir.path().join("twr.db"), Config::default());
        options.config_file = Some(dir.path().join("config.toml"));
        let hub = Hub::open(options).await.unwrap();
        let auth = hub.device_auth().unwrap();
        let code = auth.begin(vec!["read".into(), "operate".into()]).unwrap();
        let (device, token) = auth.pair(&code, "Test phone").unwrap();
        let mut local = conn(None);
        local.token = None;
        let result = hello(
            &hub,
            &mut local,
            json!({"client":"mobile-test","protocol":PROTOCOL_VERSION,"device_token":token}),
        )
        .await
        .unwrap();
        assert_eq!(result["identity"], format!("user:device:{}", device.id));
        assert!(local.device.as_ref().unwrap().allows("attention.respond"));
        assert!(!local.device.as_ref().unwrap().allows("box.token"));
        assert!(!local.device.as_ref().unwrap().allows("shell.run"));
        assert!(hello(
            &hub,
            &mut local,
            json!({"client":"cli","protocol":PROTOCOL_VERSION})
        )
        .await
        .is_err());
        let mut agent = conn(None);
        agent.token = None;
        agent.agent = Some(AgentPeer::unidentified());
        assert!(hello(
            &hub,
            &mut agent,
            json!({"client":"mobile-test","protocol":PROTOCOL_VERSION,"device_token":token})
        )
        .await
        .is_err());
        auth.revoke(&device.id).unwrap();
        assert!(auth.current(local.device.as_ref().unwrap()).revoked());
        assert!(auth.authenticate(&token).unwrap().is_none());
    }

    /// A device's request is judged by its records as they are when it comes: while they
    /// can't be read it is refused with an error to try again (never served on the scopes the
    /// device had at `hello`), the connection stays, and once they read again the device's
    /// requests are served; a device revoked since is disconnected.
    #[tokio::test]
    async fn a_device_s_request_is_refused_while_its_records_cannot_be_read() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let dir = tempfile::tempdir().unwrap();
        let mut options = HubOptions::new(dir.path().join("twr.db"), Config::default());
        options.config_file = Some(dir.path().join("config.toml"));
        let hub = Hub::open(options).await.unwrap();
        let auth = hub.device_auth().unwrap();
        let code = auth.begin(vec!["read".into()]).unwrap();
        let (device, token) = auth.pair(&code, "Test phone").unwrap();
        let records = dir.path().join("mobile").join("devices.json");
        let good = std::fs::read(&records).unwrap();
        let (a, b) = UnixStream::pair().unwrap();
        let served = tokio::spawn(connection(
            hub.clone(),
            a,
            "cli".into(),
            Arc::new(SubCount::default()),
        ));
        let (r, mut w) = b.into_split();
        let mut lines = BufReader::new(r).lines();
        let mut call = async |id: u64, method: &str, params: Value| -> Option<Value> {
            let req = json!({"id": id, "method": method, "params": params});
            w.write_all(format!("{req}\n").as_bytes()).await.unwrap();
            let line = lines.next_line().await.unwrap()?;
            Some(serde_json::from_str(&line).unwrap())
        };
        let hi =
            json!({"client": "mobile-test", "protocol": PROTOCOL_VERSION, "device_token": token});
        let r = call(1, "hello", hi).await.unwrap();
        assert_eq!(
            r["result"]["client"],
            format!("device:{}", device.id),
            "{r}"
        );
        // This hub process's session, the same in `hello` and `hub.info`.
        let session = r["result"]["hub_session"].clone();
        assert_eq!(session.as_str().map(str::len), Some(26), "{r}");
        assert_eq!(session, hub.session());
        let r = call(2, "hub.info", Value::Null).await.unwrap();
        assert!(r["result"].is_object(), "{r}");
        assert_eq!(r["result"]["hub_session"], session, "{r}");
        std::fs::write(&records, b"{\"devices\": [").unwrap();
        let r = call(3, "hub.info", Value::Null).await.unwrap();
        assert_eq!(r["error"]["code"], codes::INTERNAL, "{r}");
        assert!(
            r["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Try again"),
            "{r}"
        );
        std::fs::write(&records, &good).unwrap();
        let r = call(4, "hub.info", Value::Null).await.unwrap();
        assert!(r["result"].is_object(), "{r}");
        auth.revoke(&device.id).unwrap();
        assert_eq!(call(5, "hub.info", Value::Null).await, None);
        served.await.unwrap();
    }

    /// `device.pair_proof` is the user's alone, as `device.pair_begin` is: a paired device,
    /// even an admin one, is refused it, and so are a thread's agent and the orchestrator. For
    /// the user it gives the open invitation's proof (404 without one, 400 for a bad nonce).
    #[tokio::test]
    async fn pair_proofs_are_the_users_alone() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        use twr_core::phone_pairing::{b64url_decode, b64url_encode, pin_bytes, proof_key};
        for method in ["device.pair_proof", "device.pair_begin"] {
            assert!(METHODS.contains(&method));
            assert!(!AGENT_METHODS.contains(&method), "{method}");
            assert!(!ORCHESTRATOR_METHODS.contains(&method), "{method}");
        }
        let dir = tempfile::tempdir().unwrap();
        let mut options = HubOptions::new(dir.path().join("twr.db"), Config::default());
        options.config_file = Some(dir.path().join("config.toml"));
        let hub = Hub::open(options).await.unwrap();
        let auth = hub.device_auth().unwrap();
        let all = ["read", "operate", "terminal", "admin"]
            .map(String::from)
            .to_vec();
        let code = auth.begin(all).unwrap();
        let (_, token) = auth.pair(&code, "Admin phone").unwrap();
        let open = |hub: &Hub| {
            let (a, b) = UnixStream::pair().unwrap();
            tokio::spawn(connection(
                hub.clone(),
                a,
                "cli".into(),
                Arc::new(SubCount::default()),
            ));
            let (r, w) = b.into_split();
            (BufReader::new(r).lines(), w)
        };
        let (pin, nonce) = (pin_bytes(b"spki"), [5u8; 32]);
        let gateway = "8b0f5c7e-2a44-4b8e-9d21-6a4e1c3f7b90";
        let params = |nonce: &[u8]| json!({"nonce": b64url_encode(nonce), "pin": b64url_encode(&pin), "gateway_id": gateway});
        let (mut lines, mut w) = open(&hub);
        let mut call = async |id: u64, method: &str, params: Value| -> Value {
            let req = json!({"id": id, "method": method, "params": params});
            w.write_all(format!("{req}\n").as_bytes()).await.unwrap();
            serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap()
        };
        let r = call(
            1,
            "hello",
            json!({"client": "cli", "protocol": PROTOCOL_VERSION}),
        )
        .await;
        assert!(r["result"].is_object(), "{r}");
        let r = call(2, "device.pair_proof", params(&nonce)).await;
        assert_eq!(r["error"]["code"], codes::NOT_FOUND, "{r}");
        let r = call(3, "device.pair_begin", json!({"scopes": ["read"]})).await;
        let code = r["result"]["code"].as_str().unwrap().to_owned();
        let r = call(4, "device.pair_proof", params(&nonce)).await;
        let proof = b64url_decode(r["result"]["proof"].as_str().unwrap()).unwrap();
        let key = proof_key(&code).unwrap();
        assert!(twr_core::phone_pairing::verify_pin_proof(
            &key, &pin, &nonce, gateway, &proof
        ));
        let r = call(5, "device.pair_proof", params(&nonce[..16])).await;
        assert_eq!(r["error"]["code"], codes::BAD_REQUEST, "{r}");
        let mut bad_id = params(&nonce);
        bad_id["gateway_id"] = json!("x");
        let r = call(6, "device.pair_proof", bad_id).await;
        assert_eq!(r["error"]["code"], codes::BAD_REQUEST, "{r}");
        // A device, admin included, never asks for one.
        let (mut lines, mut w) = open(&hub);
        let mut call = async |id: u64, method: &str, params: Value| -> Value {
            let req = json!({"id": id, "method": method, "params": params});
            w.write_all(format!("{req}\n").as_bytes()).await.unwrap();
            serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap()
        };
        let hi =
            json!({"client": "mobile-test", "protocol": PROTOCOL_VERSION, "device_token": token});
        let r = call(1, "hello", hi).await;
        assert!(
            r["result"]["identity"]
                .as_str()
                .unwrap()
                .starts_with("user:device:"),
            "{r}"
        );
        for (id, method) in [(2, "device.pair_proof"), (3, "device.pair_begin")] {
            let r = call(id, method, params(&nonce)).await;
            assert_eq!(r["error"]["code"], codes::UNAUTHORIZED, "{method}: {r}");
        }
    }

    /// A peer whose credentials cannot be read, or name no pid the hub can see, is no user: it
    /// is an agent of no thread, restricted to [`AGENT_METHODS`] and starting no job; the
    /// hub's own process (its in-process clients) stays the user.
    #[tokio::test]
    async fn a_peer_the_hub_cannot_identify_is_an_agent_of_no_thread() {
        let me = std::process::id();
        let unreadable = Err(std::io::Error::other("no SO_PEERCRED"));
        for cred in [unreadable, Ok(None), Ok(Some(0)), Ok(Some(-1))] {
            assert!(
                matches!(peer_pid(cred, me), PeerPid::Unknown(_)),
                "an unidentified peer"
            );
        }
        assert_eq!(peer_pid(Ok(Some(me as i32)), me), PeerPid::Hub(me));
        assert_eq!(peer_pid(Ok(Some(4242)), me), PeerPid::Other(4242));

        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::open(HubOptions::new(
            dir.path().join("twr.db"),
            Config::default(),
        ))
        .await
        .unwrap();
        let c = Conn {
            client: "c".into(),
            upload_uid: Some(unsafe { libc::geteuid() }),
            device: None,
            token: None,
            agent: Some(AgentPeer::unidentified()),
            peer: None,
            opened_by: None,
            id: 0,
        };
        let agent = c.restricted().expect("restricted");
        assert_eq!(c.identity(&Caller::user("c")), "agent:unknown");
        let e = agent_thread(&hub, agent).unwrap_err();
        assert_eq!(e.code, codes::RELAY_FORBIDDEN);
        assert!(
            e.message.starts_with("a process twr cannot identify:"),
            "{e:?}"
        );
        assert!(agent_refused(agent)
            .message
            .contains("a process twr cannot identify (the connection's peer credentials"));
    }

    /// The hub's subscriptions: a connection holds at most [`SUBS_PER_CONNECTION`]; agents'
    /// connections together take at most [`AGENT_SUBS_MAX`], which leaves the user's clients
    /// room up to [`SUBS_MAX`]; a slot let go (its subscription ended) is free again.
    #[test]
    fn subscriptions_are_bounded_per_connection_and_hub_wide() {
        let count = Arc::new(SubCount::default());
        let e = sub_slot(&count, SUBS_PER_CONNECTION, false).err().unwrap();
        assert_eq!(e.code, codes::CONFLICT);
        assert!(
            e.message.contains("holds 16 subscriptions already"),
            "{e:?}"
        );
        let agents: Vec<SubSlot> = (0..AGENT_SUBS_MAX)
            .map(|_| sub_slot(&count, 0, true).ok().unwrap())
            .collect();
        assert!(
            sub_slot(&count, 0, true).is_err(),
            "agents have taken theirs"
        );
        let users: Vec<SubSlot> = (AGENT_SUBS_MAX..SUBS_MAX)
            .map(|_| sub_slot(&count, 0, false).ok().unwrap())
            .collect();
        let e = sub_slot(&count, 0, false).err().unwrap();
        assert!(
            e.message.contains("as many subscriptions as it takes"),
            "{e:?}"
        );
        assert_eq!(count.all.load(Ordering::SeqCst), SUBS_MAX);
        drop(agents);
        assert_eq!(count.agents.load(Ordering::SeqCst), 0);
        assert_eq!(count.all.load(Ordering::SeqCst), SUBS_MAX - AGENT_SUBS_MAX);
        assert!(sub_slot(&count, 0, true).is_ok());
        drop(users);
        assert_eq!(count.all.load(Ordering::SeqCst), 0);
    }

    /// [`METHODS`] is every method the server dispatches (each string arm of its dispatch
    /// matches, read from this file), and the agent's and the orchestrator's lists name only
    /// methods of it.
    #[test]
    fn methods_are_every_dispatched_method() {
        let mut dispatched: Vec<&str> = include_str!("server.rs")
            .lines()
            .filter_map(|l| {
                let rest = l.trim_start().strip_prefix('"')?;
                let (name, after) = rest.split_once('"')?;
                after.trim_start().starts_with("=>").then_some(name)
            })
            .collect();
        dispatched.sort_unstable();
        let mut methods = METHODS.to_vec();
        methods.sort_unstable();
        assert_eq!(methods, dispatched);
        for m in AGENT_METHODS.iter().chain(ORCHESTRATOR_METHODS) {
            assert!(METHODS.contains(m), "{m}");
        }
    }

    /// The orchestrator token is only presented, and only keeps working, while the connection's
    /// peer pid still names the process that opened it: when the start time
    /// recorded at accept is no longer that pid's (the opener exited and its pid was reused,
    /// simulated by recording another one), or none was recorded, the walk shows nothing and
    /// the connection is refused and restricted, also under the test hook that skips the walk.
    #[tokio::test]
    async fn the_token_needs_the_process_that_opened_the_connection() {
        let dir = tempfile::tempdir().unwrap();
        let me = std::process::id();
        let opened = reap::process_start_time(me).unwrap();
        for unverified in [false, true] {
            let mut opts = HubOptions::new(dir.path().join("twr.db"), Config::default());
            opts.orchestrator_token_unverified = unverified;
            let hub = Hub::open(opts).await.unwrap();
            for gone in [Some(opened + 1), None] {
                let c = conn(gone);
                if !unverified {
                    assert!(matches!(
                        token_runtime_walk(&hub, &c, me, "t").await,
                        TokenWalk::OpenerGone
                    ));
                }
                let mut c = conn(gone);
                assert!(!orchestrator_peer(&hub, &mut c, "t").await, "{gone:?}");
                let mut c = conn(gone);
                let e = still_orchestrator(&hub, &mut c).await.unwrap_err();
                assert_eq!(e.code, codes::UNAUTHORIZED);
                assert!(
                    e.message
                        .contains("the process that opened this connection is gone"),
                    "{e:?}"
                );
                if !unverified {
                    assert_eq!(
                        c.agent.map(|a| a.why),
                        Some(AgentWhy::Unresolved(AncestryEnd::Gone))
                    );
                }
            }
            // The process that opened it: the walk goes on (no orchestrator here, so it shows
            // nothing), and the test hook accepts it.
            let c = conn(Some(opened));
            assert!(matches!(
                token_runtime_walk(&hub, &c, me, "t").await,
                TokenWalk::Not(_)
            ));
            let mut c = conn(Some(opened));
            assert_eq!(orchestrator_peer(&hub, &mut c, "t").await, unverified);
            let mut c = conn(Some(opened));
            assert_eq!(still_orchestrator(&hub, &mut c).await.is_ok(), unverified);
            drop(hub);
        }
    }
}
