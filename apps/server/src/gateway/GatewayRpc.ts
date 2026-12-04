/**
 * GatewayRpc - private RPC methods for the Uni gateway that fronts this server.
 *
 * They are served on the same WebSocket as `WsRpcGroup` but are not part of
 * `@t3tools/contracts`: the app never calls them. The gateway answers `subscribeVcsStatus`
 * itself and follows `gateway.subscribeVcsRefreshRequests` to learn of the refreshes code in
 * this server asks for.
 *
 * @module GatewayRpc
 */
import { EnvironmentAuthorizationError, VcsStatusRemoteResult } from "@t3tools/contracts";
import * as Schema from "effect/Schema";
import * as Rpc from "effect/unstable/rpc/Rpc";
import * as RpcGroup from "effect/unstable/rpc/RpcGroup";

export const GATEWAY_WS_METHODS = {
  subscribeVcsRefreshRequests: "gateway.subscribeVcsRefreshRequests",
  vcsStatusPr: "gateway.vcsStatusPr",
} as const;

export const GatewayVcsRefreshRequest = Schema.Struct({
  sequence: Schema.Number,
  cwd: Schema.String,
  scope: Schema.Literals(["local", "full"]),
});

export const GatewaySubscribeVcsRefreshRequestsRpc = Rpc.make(
  GATEWAY_WS_METHODS.subscribeVcsRefreshRequests,
  {
    payload: Schema.Struct({}),
    success: GatewayVcsRefreshRequest,
    error: EnvironmentAuthorizationError,
    stream: true,
  },
);

/**
 * The change request of a branch, for the gateway's remote status: looked up by this server's
 * source-control providers, with their caches (two minutes, twenty seconds after a failure,
 * the last one known kept through failures). `invalidate` bumps the lookup's epoch, as an
 * explicit refresh does here. Any failure answers `null`, as the status here does.
 */
export const GatewayVcsStatusPrRpc = Rpc.make(GATEWAY_WS_METHODS.vcsStatusPr, {
  payload: Schema.Struct({ cwd: Schema.String, invalidate: Schema.Boolean }),
  success: Schema.Struct({ pr: VcsStatusRemoteResult.fields.pr }),
  error: EnvironmentAuthorizationError,
});

export const GatewayRpcGroup = RpcGroup.make(
  GatewaySubscribeVcsRefreshRequestsRpc,
  GatewayVcsStatusPrRpc,
);
