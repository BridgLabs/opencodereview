import { useMutation, useQueryClient } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { useState } from "react";
import { cx, DSButton, DSError, DSInput } from "../../components/DesignSystem";
import { setupApi } from "../../services/setupApi";
import type { AiAccount, ReviewEngine } from "../../types";
import { formatError } from "../lib/utils";
import { ENGINES_QUERY_KEY, providerName } from "./AccountsPanel";

type Provider = AiAccount["provider"];

const groupClass = "flex flex-col overflow-hidden rounded-xl border border-line/70 bg-surface";
/** Providers whose model list is read from the provider instead of shipping with the app. */
const LISTED: Provider[] = ["codex", "opencode", "cursor"];
/** The shape `claude --model` takes an exact model id in, as the server checks it. */
const CLAUDE_MODEL = /^[a-z0-9][a-z0-9._-]{0,99}$/;

/** Settings → Providers → a provider: the model and effort its reviews run on. */
export function ProviderModel({ provider, engine }: { provider: Provider; engine: ReviewEngine }) {
  const queryClient = useQueryClient();
  const [exact, setExact] = useState("");
  const save = useMutation({
    mutationFn: (choice: { model: string; effort: string }) => setupApi.saveReviewEngine({ provider, ...choice }),
    onSuccess: (data) => {
      queryClient.setQueryData(ENGINES_QUERY_KEY, data);
      setExact("");
    },
  });
  const refresh = useMutation({
    mutationFn: setupApi.refreshReviewModels,
    onSuccess: (data) => queryClient.setQueryData(ENGINES_QUERY_KEY, data.engines),
  });
  const model = engine.models.find((item) => item.id === engine.model);
  const typed = exact.trim();
  const failed = refresh.data?.failed ?? [];
  return (
    <div className="flex flex-col gap-2">
      <h3 className="px-1 text-small font-semibold text-fg">Model</h3>
      <div className={cx(groupClass, "divide-y divide-line")}>
        <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
          <div>
            <div className="text-small font-medium text-fg">Model</div>
            <div className="text-caption text-fg-subtle">
              {provider === "claude"
                ? "The latest model of each family, or the exact model set below."
                : "The model reviews run on with this provider."}
            </div>
          </div>
          <div className="flex items-center gap-2">
            {LISTED.includes(provider) && (
              <DSButton
                aria-label="Refresh models"
                title={`Read ${providerName[provider]}'s model list again`}
                disabled={refresh.isPending}
                onClick={() => refresh.mutate()}
              >
                <RefreshCw className={cx("size-3.5", refresh.isPending && "animate-spin")} />
                Refresh
              </DSButton>
            )}
            {engine.models.length > 1 && (
              <select
                aria-label={`${providerName[provider]} model`}
                className="h-9 rounded-lg border border-line bg-surface-muted px-3 text-small text-fg outline-none focus:border-line-strong"
                value={engine.model}
                disabled={save.isPending}
                onChange={(event) => {
                  const next = engine.models.find((item) => item.id === event.target.value);
                  save.mutate({
                    model: event.target.value,
                    effort: next?.efforts.includes(engine.effort) ? engine.effort : (next?.defaultEffort ?? ""),
                  });
                }}
              >
                {engine.models.map((item) => (
                  <option key={item.id} value={item.id}>
                    {item.label}
                  </option>
                ))}
              </select>
            )}
          </div>
        </div>
        {provider === "claude" && (
          <form
            className="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
            onSubmit={(event) => {
              event.preventDefault();
              if (CLAUDE_MODEL.test(typed)) save.mutate({ model: typed, effort: engine.effort });
            }}
          >
            <div>
              <div className="text-small font-medium text-fg">Exact model</div>
              <div className="text-caption text-fg-subtle">A Claude model id, such as claude-opus-5-6.</div>
            </div>
            <div className="flex items-center gap-2">
              <DSInput
                aria-label="Exact Claude model"
                placeholder="claude-opus-5-6"
                value={exact}
                maxLength={100}
                spellCheck={false}
                autoCapitalize="off"
                className="w-56"
                onChange={(event) => setExact(event.target.value)}
              />
              <DSButton type="submit" disabled={save.isPending || !CLAUDE_MODEL.test(typed)}>
                Use
              </DSButton>
            </div>
          </form>
        )}
        {model && model.efforts.length > 0 && (
          <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
            <div>
              <div className="text-small font-medium text-fg">Effort</div>
              <div className="text-caption text-fg-subtle">
                More effort finds subtler issues and uses more of your plan.
              </div>
            </div>
            <fieldset className="flex flex-wrap gap-1" aria-label="Effort">
              {model.efforts.map((effort) => (
                <button
                  key={effort}
                  type="button"
                  aria-pressed={effort === engine.effort}
                  disabled={save.isPending}
                  className={cx(
                    "h-8 cursor-pointer rounded-md px-3 text-caption font-medium capitalize transition-colors",
                    effort === engine.effort ? "bg-fg text-canvas" : "bg-surface-muted text-fg-muted hover:text-fg",
                  )}
                  onClick={() => save.mutate({ model: engine.model, effort })}
                >
                  {effort}
                </button>
              ))}
            </fieldset>
          </div>
        )}
      </div>
      {save.error && <DSError>{formatError(save.error)}</DSError>}
      {refresh.error && <DSError>{formatError(refresh.error)}</DSError>}
      {failed.length > 0 && (
        <DSError>{`Couldn't read ${failed.join(", ")}'s models; the last list stands. Check the account's sign-in and try again.`}</DSError>
      )}
    </div>
  );
}
