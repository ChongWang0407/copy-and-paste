import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { ClipboardEntry } from "../../shared/types";
import { entryMatchesType, type TypeFilter } from "../../shared/lib/clipboardTypes";
import { isTauriRuntime } from "../../shared/lib/tauriRuntime";

const PAGE_SIZE = 80;
const MAX_FETCH = 1000;

const activityAt = (item: ClipboardEntry) => item.sort_at || item.timestamp;

export const compareEntries = (a: ClipboardEntry, b: ClipboardEntry) => {
  if (a.is_pinned !== b.is_pinned) return a.is_pinned ? -1 : 1;
  if (a.is_pinned) {
    const byOrder = (b.pinned_order || 0) - (a.pinned_order || 0);
    if (byOrder) return byOrder;
  }
  return activityAt(b) - activityAt(a) || b.id - a.id;
};

/**
 * The list on screen. `search` is what was submitted (Search button / Return),
 * not what is being typed: the list doesn't move while typing.
 */
export const useHistory = (search: string, typeFilter: TypeFilter | null, ready: boolean) => {
  const [items, setItems] = useState<ClipboardEntry[]>([]);
  const [hasMore, setHasMore] = useState(false);
  const [loading, setLoading] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const offsetRef = useRef(0);
  const sequenceRef = useRef(0);
  const term = search.trim();

  const paging = useRef(false);
  const refreshing = useRef(false);
  const requestPage = useCallback((offset: number, limit: number) =>
    invoke<ClipboardEntry[]>(term ? "search_clipboard_history" : "get_clipboard_history", {
      offset, limit, contentType: typeFilter ?? undefined, ...(term && { searchTerm: term }),
    }), [term, typeFilter]);

  const fetchFirstPage = useCallback(async (keepLoaded = false) => {
    if (!isTauriRuntime()) return;
    const sequence = ++sequenceRef.current;
    const count = keepLoaded ? Math.max(PAGE_SIZE, offsetRef.current) : PAGE_SIZE;
    refreshing.current = true;
    try {
      const rows: ClipboardEntry[] = [];
      while (rows.length <= count) {
        const size = Math.min(MAX_FETCH, count + 1 - rows.length);
        const batch = await requestPage(rows.length, size);
        if (sequence !== sequenceRef.current) return;
        rows.push(...batch);
        if (batch.length < size) break;
      }
      setHasMore(rows.length > count);
      const page = rows.slice(0, count);
      offsetRef.current = page.length;
      setItems(Array.from(new Map(page.map((item) => [item.id, item])).values()));
      setLoaded(true);
    } catch (error) {
      console.error("History failed to load", error);
    } finally {
      if (sequence === sequenceRef.current) refreshing.current = false;
    }
  }, [requestPage]);

  const loadMore = useCallback(async () => {
    if (paging.current || refreshing.current || !hasMore) return;
    const sequence = sequenceRef.current;
    paging.current = true;
    setLoading(true);
    try {
      const rows = await requestPage(offsetRef.current, PAGE_SIZE + 1);
      if (sequence !== sequenceRef.current) return;
      const page = rows.slice(0, PAGE_SIZE);
      offsetRef.current += page.length;
      setItems((prev) => {
        const known = new Set(prev.map((item) => item.id));
        return [...prev, ...page.filter((item) => !known.has(item.id))];
      });
      setHasMore(rows.length > PAGE_SIZE);
    } catch (error) {
      console.error("History failed to load", error);
    } finally {
      paging.current = false;
      setLoading(false);
    }
  }, [hasMore, requestPage]);

  useEffect(() => {
    if (ready) void fetchFirstPage();
  }, [fetchFirstPage, ready]);

  const fetchRef = useRef(fetchFirstPage);
  fetchRef.current = fetchFirstPage;
  const termRef = useRef(term);
  termRef.current = term;
  const filterRef = useRef(typeFilter);
  filterRef.current = typeFilter;

  const itemsRef = useRef(items);
  itemsRef.current = items;

  useEffect(() => {
    if (!isTauriRuntime()) return;
    const subscriptions = [
      listen<ClipboardEntry>("clipboard-updated", ({ payload }) => {
        if (termRef.current || refreshing.current || paging.current) {
          void fetchRef.current(true);
          return;
        }
        const previous = itemsRef.current;
        const rest = previous.filter((item) => item.id !== payload.id);
        if (!entryMatchesType(payload.content_type, filterRef.current)) {
          if (rest.length !== previous.length) void fetchRef.current(true);
          return;
        }
        const cap = Math.max(PAGE_SIZE, offsetRef.current);
        const merged = [payload, ...rest].sort(compareEntries);
        if (merged.length > cap) setHasMore(true);
        const page = merged.slice(0, cap);
        itemsRef.current = page;
        offsetRef.current = page.length;
        setItems(page);
      }),
      listen<number>("clipboard-removed", () => void fetchRef.current(true)),
      listen("clipboard-changed", () => void fetchRef.current(true)),
      // A searched word may be in an image that has only now been read.
      listen("clipboard-ocr-ready", () => {
        if (termRef.current) void fetchRef.current(true);
      }),
    ];
    return () => {
      subscriptions.forEach((subscription) => void subscription.then((off) => off()));
    };
  }, []);

  const visible = useMemo(
    () => items.filter((item) => entryMatchesType(item.content_type, typeFilter)).sort(term ? (a, b) => activityAt(b) - activityAt(a) || b.id - a.id : compareEntries),
    [items, typeFilter, term]
  );

  return { items: visible, setItems, hasMore, loading, loaded, loadMore, refetch: fetchFirstPage };
};
