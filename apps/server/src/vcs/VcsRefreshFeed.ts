/**
 * VcsRefreshFeed - the status refreshes that code inside this server asks for.
 *
 * The Uni gateway in front of this server owns `subscribeVcsStatus` and keeps its own status
 * broadcaster, so the refreshes that only code here knows to ask for (after a provider turn, a
 * checkpoint, a stacked git action or a new worktree) reach it through this feed, over the
 * private `gateway.subscribeVcsRefreshRequests` stream. Each request carries a sequence number
 * so that a gateway with several connections to this server applies it once.
 *
 * @module VcsRefreshFeed
 */
import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as PubSub from "effect/PubSub";
import * as Ref from "effect/Ref";
import * as Stream from "effect/Stream";

export type VcsRefreshScope = "local" | "full";

export interface VcsRefreshRequest {
  readonly sequence: number;
  readonly cwd: string;
  readonly scope: VcsRefreshScope;
}

export class VcsRefreshFeed extends Context.Service<
  VcsRefreshFeed,
  {
    readonly publish: (cwd: string, scope: VcsRefreshScope) => Effect.Effect<void>;
    readonly requests: Stream.Stream<VcsRefreshRequest>;
  }
>()("t3/vcs/VcsRefreshFeed") {}

export const make = Effect.gen(function* () {
  const pubsub = yield* Effect.acquireRelease(PubSub.unbounded<VcsRefreshRequest>(), (p) =>
    PubSub.shutdown(p),
  );
  const sequence = yield* Ref.make(0);
  return VcsRefreshFeed.of({
    publish: (cwd, scope) =>
      Ref.updateAndGet(sequence, (n) => n + 1).pipe(
        Effect.flatMap((n) => PubSub.publish(pubsub, { sequence: n, cwd, scope })),
        Effect.asVoid,
      ),
    requests: Stream.fromPubSub(pubsub),
  });
});

export const layer = Layer.effect(VcsRefreshFeed, make);
