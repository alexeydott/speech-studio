import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ContextType } from "react";
import { errorText } from "../voices";
import i18n from "../i18n";
import type { SpeechProject } from "../speech";
import type { ActingContext, StyleUndoReceipt } from "./editor";
import type { StyleRevision } from "./types";
import { ActingLeaseExpired, actingTransport, type ActingTransport, type Session } from "./transport";

type Inputs = {
  pid: string; project: SpeechProject | null; revision?: number; disabled: boolean;
  isPending(): boolean;
  refresh(): void;
};

type EditorContext = NonNullable<ContextType<typeof ActingContext>>;
type StyleNotice = { session: Session; receipt: StyleUndoReceipt };

export function useActingSession({ pid, project, revision, disabled, isPending, refresh }: Inputs, transport: ActingTransport = actingTransport) {
  const [editor, setEditor] = useState(() => crypto.randomUUID());
  const [read, setRead] = useState<{ project: SpeechProject; session: Session; value: EditorContext }>();
  const [notice, setNotice] = useState<StyleNotice>();
  const [measured,setMeasured] = useState<{session: Session; style: StyleRevision}>();
  const [undoError, setUndoError] = useState<{pid: string; message: string}>();
  const pendingReceipt = useRef<StyleNotice | undefined>(undefined);
  const [error, setError] = useState("");
  const [expiredSession, setExpired] = useState<Session>();
  const expired = expiredSession?.pid === pid && expiredSession?.editor === editor;
  const absent = useRef<string | undefined>(undefined);
  const lease = useRef<Session | undefined>(undefined);
  const request = useRef<AbortController | undefined>(undefined);
  useEffect(() => {
    const close = () => {
      request.current?.abort();
      const session = lease.current;
      if (!session || session.pid !== pid) return;
      lease.current = undefined;
      void transport.close(session).catch((e: unknown) => console.warn("Acting editor close failed", e));
    };
    window.addEventListener("pagehide", close);
    return () => { window.removeEventListener("pagehide", close); close(); };
  }, [pid, transport]);

  const revisionMismatch = useRef("");
  const callbacks = useRef({ isPending, refresh });
  useLayoutEffect(() => { callbacks.current = { isPending, refresh }; }, [isPending, refresh]);

  useEffect(() => {
    if (!project || revision === undefined || disabled || expired || absent.current === pid) return;
    const op = new AbortController();
    request.current = op;
    const previous = lease.current?.pid === pid && lease.current.editor === editor ? lease.current : undefined;
    const expire = (expiredLease: Session) => {
      const current = lease.current;
      if (!current || current.pid !== expiredLease.pid || current.editor !== expiredLease.editor || current.nonce !== expiredLease.nonce) return;
      request.current?.abort();
      pendingReceipt.current = undefined;
      setNotice(undefined);
      setUndoError(undefined);
      setRead(undefined);
      setExpired(expiredLease);
    };
    void transport.read(pid, editor, op.signal, previous?.nonce).then(data => {
      if (op.signal.aborted) return;
      setError("");
      if (!data) { absent.current = pid; setRead(undefined); return; }
      lease.current = { pid, editor, nonce: data.nonce, revision: data.revision };
      if (data.revision !== revision) {
        setRead(undefined);
        const mismatch = JSON.stringify([pid, revision, data.revision]);
        if (mismatch !== revisionMismatch.current) {
          revisionMismatch.current = mismatch;
          callbacks.current.refresh();
        } else setError(i18n.t("speech.deliveryChanged"));
        return;
      }
      revisionMismatch.current = "";
      const { nonce, styles, blocks } = data;
      const session: Session = { pid, nonce, editor, revision, onExpired: () => expire({ pid, nonce, editor, revision }) };
      const requireCurrent = () => {
        if (op.signal.aborted || callbacks.current.isPending()) throw new Error(i18n.t("speech.deliveryChanged"));
      };
      const scopes: EditorContext["blocks"] = new Map(project.chapters.flatMap(chapter => chapter.blocks.flatMap(block => {
        if (!Object.hasOwn(blocks, block.id)) return [];
        const dto = blocks[block.id];
        const key = JSON.stringify([editor, revision, block.id, dto.key]);
        return [[block.id, transport.bind(session, block.id, { ...dto, key, referenceReviewEnabled:data.referenceReviewEnabled === true }, styles, requireCurrent, () => callbacks.current.refresh(),
          block.review === "approved" || block.approved_take != null, data.lineEnabled === true, data.linePrivateAuditionEnabled === true, data.jevAdvisoryEnabled === true,
          receipt => {
            const active = lease.current;
            if (active?.pid !== pid || active.editor !== editor || active.nonce !== nonce || active.revision > receipt.revision) return;
            const next = {session,receipt};
            pendingReceipt.current = next;
            setUndoError(undefined);
            setNotice(next);
          })] as const];
      })));
      const batch = data.batchEnabled === true ? transport.batch(session, requireCurrent, () => callbacks.current.refresh()) : undefined;
      const proposals = data.agentProposalsEnabled === true ? transport.proposals(session, requireCurrent) : undefined;
      setRead({ project, session, value: { pid, blocks: scopes, batch, proposals, scenes: transport.scenes(session, requireCurrent, () => callbacks.current.refresh()) } });
    }).catch(e => {
      if (!op.signal.aborted) {
        if (e instanceof ActingLeaseExpired && previous) expire(previous);
        else { setRead(undefined); setError(errorText(e)); }
      }
    });
    return () => { op.abort(); };
  }, [pid, project, revision, disabled, expired, transport, editor]);

  const value = !disabled && !expired && read?.value.pid === pid && read.project === project && read.session.revision === revision ? read.value : null;
  const own = notice?.session.pid === pid ? notice : undefined;
  const stale = !!own && ((revision ?? -1) > own.receipt.revision ||
    (!!value && read?.session.nonce !== own.session.nonce));
  const ready = !!own && !stale && !!value?.scenes && revision === own.receipt.revision;
  const dismissUndo = () => {
    pendingReceipt.current = undefined;
    setNotice(undefined);
    setUndoError(undefined);
  };
  const undoStyle = async () => {
    if (!own || !ready || own !== pendingReceipt.current || callbacks.current.isPending() ||
      lease.current?.pid !== own.session.pid || lease.current.nonce !== own.session.nonce ||
      lease.current.editor !== own.session.editor || lease.current.revision !== own.receipt.revision ||
      !value?.scenes) return;
    // Claim locally before awaiting: no duplicate request or replay after a
    // lost response. The server independently checks the exact inverse delta.
    dismissUndo();
    try { await value.scenes.undo(own.receipt.undo_id); }
    catch (e) {
      if (!pendingReceipt.current && lease.current?.pid === own.session.pid && lease.current.nonce === own.session.nonce) {
        setUndoError({ pid, message: errorText(e) });
      }
    }
  };
  const styleUndo = own || undoError?.pid === pid ? {
    ready, stale, undo: undoStyle, dismiss: dismissUndo, error: undoError?.pid === pid ? undoError.message : undefined,
  } : undefined;
  const reset = () => {
    if (!expired || disabled || callbacks.current.isPending()) return;
    if (lease.current?.nonce !== expiredSession?.nonce) return;
    lease.current = undefined;
    revisionMismatch.current = "";
    setError("");
    setExpired(undefined);
    setEditor(crypto.randomUUID());
  };
  const ownScope = read?.session;
  const matchingDraft = measured && ownScope && measured.session.pid === ownScope.pid &&
    measured.session.nonce === ownScope.nonce && measured.session.editor === ownScope.editor &&
    measured.session.revision === ownScope.revision ? measured.style : undefined;
  const context = useMemo(() => value && ownScope ? {
    ...value, measuredStyle: matchingDraft,
    setMeasuredStyle: (style?: StyleRevision) => {
      const live = lease.current;
      if (callbacks.current.isPending() || live?.pid !== ownScope.pid || live?.nonce !== ownScope.nonce ||
          live?.editor !== ownScope.editor || live?.revision !== ownScope.revision) return;
      setMeasured(style ? {session: ownScope,style} : undefined);
    },
  } : null, [value,ownScope,matchingDraft]);
  return { value: context, error, styleUndo, expired, canReset: !!expired && !disabled, reset };
}
