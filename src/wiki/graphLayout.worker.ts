import { computeWikiGraphLayout } from "./graphLayout";
import type { WikiGraph } from "./graph";

self.onmessage = ({data}: MessageEvent<WikiGraph>) => {
  self.postMessage(computeWikiGraphLayout(data, "force"));
};
