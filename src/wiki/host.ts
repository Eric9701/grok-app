/** Binds a knowledge-base compile to the host `wiki_ingest` command. */

import * as api from "@/lib/api";
import type { IngestResult, IngestStage } from "./engine";

export async function ingestWithAtlas(
  project: string,
  sourcePath: string,
  modelId?: string,
  onProgress?: (stage: IngestStage) => void,
  force?: boolean,
): Promise<IngestResult> {
  let unlisten = () => {};
  if (onProgress) {
    unlisten = await api.listen<{ project?: string; source?: string; stage?: IngestStage }>(
      "wiki://ingest-stage",
      (payload) => {
        if (payload?.project === project && payload?.source === sourcePath && payload.stage) {
          onProgress(payload.stage);
        }
      },
    );
  }
  try {
    return await api.wikiIngest(project, sourcePath, modelId, force);
  } finally {
    unlisten();
  }
}
