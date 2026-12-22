// Resource keys that change only when a value in them does.

import { type Accessor, createMemo, type Resource } from "solid-js";

/**
 * Wraps a resource key built as a fresh object. `createResource` refetches whenever its key function runs
 * again, even with the same values. That happens whenever something the props read is replaced by an equal value,
 * such as the graph swapping in a new row for the selected commit while history loads. A refetch clears what the
 * user selected in the view and redraws it, so the key is compared by value here.
 */
export function stableKey<T>(make: () => T): Accessor<T> {
  return createMemo(make, undefined, { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
}

/**
 * Reads a `createResource` without throwing when it is in the errored state (SolidJS throws on `resource()`
 * when `resource.error` is set), while preserving the previous value during `refreshing`.
 */
export function ready<T>(resource: Resource<T>): T | undefined {
  return resource.state === "errored" ? undefined : resource();
}
