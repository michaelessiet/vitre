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
import { EnvironmentAuthorizationError } from "@t3tools/contracts";
import * as Schema from "effect/Schema";
import * as Rpc from "effect/unstable/rpc/Rpc";
import * as RpcGroup from "effect/unstable/rpc/RpcGroup";

export const GATEWAY_WS_METHODS = {
  subscribeVcsRefreshRequests: "gateway.subscribeVcsRefreshRequests",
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

export const GatewayRpcGroup = RpcGroup.make(GatewaySubscribeVcsRefreshRequestsRpc);
