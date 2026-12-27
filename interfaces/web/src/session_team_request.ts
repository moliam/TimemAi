// The transport and the one request/response hook every team dialog shares
// (creation, roster edit, roles confirmation). The Host owns every team fact;
// a dialog keeps a local draft, submits once, and closes only on the Host's
// typed result — an ACK is not a receipt, and a reply of another command in
// flight is left for its own consumer.
import { useEffect, useRef, useState, type MutableRefObject } from "react";
import type { StringKey } from "./i18n";
import { clientId, type ClientCommand } from "./protocol";

export type TeamTransport = {
  disabled: boolean;
  send: (command: ClientCommand, id: string) => boolean;
  forget: (id: string) => void;
  /** The shared reply map; a team reply consumer ignores any other reply. */
  reply: MutableRefObject<Map<string, (reply: never) => boolean>>;
};

/** An `accepted` (or `committed`) ACK for a command whose success is a
 * projection, not a typed reply (`session_group_delete`: the team disappears
 * from the list). `main.tsx` routes it to the reply consumer like a result;
 * the ACK only releases the dialog's buttons, it never supplies any team fact. */
export type AckOnly = { request_id: string; accepted: true };

/** The `accept` guard for an ACK-only command: it takes only its own ACK. */
export function isAckOnly(reply: unknown): reply is AckOnly {
  return typeof reply === "object" && reply !== null && "accepted" in reply && "request_id" in reply;
}

/** Shared request/response plumbing for a team write (creation, the roster
 * edit, the roles confirmation, deleting an empty team). The reply map is
 * the one `main.tsx` routes the command's result (and a rejected ack) into;
 * the request is registered under its command id and disposed on completion,
 * timeout or unmount. `accept` is the result shape the caller waits for; a
 * reply that is not that shape is left for its own consumer. */
export function useTeamRequest<R extends { request_id: string }>(
  transport: Pick<TeamTransport, "send" | "forget" | "reply">,
  key: string,
  accept: (reply: unknown) => reply is R,
  errorLabel: (error: string) => StringKey,
  unconfirmed: StringKey,
) {
  const pending = useRef<{ id: string; timer: number } | null>(null);
  const transportRef = useRef({ send: transport.send, forget: transport.forget });
  transportRef.current = { send: transport.send, forget: transport.forget };
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<StringKey>();
  const stopWaiting = () => {
    const request = pending.current;
    if (request) {
      window.clearTimeout(request.timer);
      transport.reply.current.delete(request.id);
      transportRef.current.forget(request.id);
      pending.current = null;
    }
  };
  const onDone = useRef<((result: R) => void) | undefined>(undefined);
  const receive = (response: unknown) => {
    // A rejection is read first: the lead reply guard accepts the rejected
    // ack shape too, and an error must never be taken for a result.
    const rejected = response && typeof response === "object" && "error" in (response as object)
      ? (response as { request_id?: string; error: string })
      : null;
    if (rejected) {
      if (rejected.request_id !== pending.current?.id) return false;
      stopWaiting();
      setBusy(false);
      setError(errorLabel(rejected.error));
      return true;
    }
    if (!accept(response)) return false;
    const ok = response as R;
    if (ok.request_id !== pending.current?.id) return false;
    stopWaiting();
    setBusy(false);
    onDone.current?.(ok);
    return true;
  };
  const submit = (command: ClientCommand, done?: (result: R) => void) => {
    if (pending.current) return;
    onDone.current = done;
    const id = clientId(key);
    setBusy(true);
    setError(undefined);
    const timer = window.setTimeout(() => {
      stopWaiting();
      setBusy(false);
      setError(unconfirmed);
    }, 10000);
    pending.current = { id, timer };
    transport.reply.current.set(id, receive as (reply: never) => boolean);
    if (!transportRef.current.send(command, id)) {
      stopWaiting();
      setBusy(false);
      setError(unconfirmed);
    }
  };
  useEffect(() => () => { stopWaiting(); }, []); // eslint-disable-line react-hooks/exhaustive-deps
  return { submit, busy, error, clearError: () => setError(undefined) };
}
