# 待决问题（M1 执行期）

## Q-1（C-81-2，第 82 轮已裁定关闭；保留作演进轨迹）

- 第 81 轮 C-81-2 要求：写 `HttpFetcher` 之前先跑一次伪造型号负例，确认伪造型号返回**空** `specItems`。
- 现状：`core/fetch` 只落了接口与 `FetchOutcome` 五类，**未写 HTTP 实现**。
- 未做的原因：伪造型号实测需要访问官网参数接口（域名在 `.env.local` 的 `SPEC_API_BASE`，不入库），
  这是联网动作，且需要确认接口的请求形态（GET/POST、参数名）。本轮未擅自发起。
- **第 82 轮裁定（2026-12-08）**：URL 认定撤销，B 形态存在判据改为 step1 `productSoftware` 的 `data` 非空；
  接口形态由 `scripts/spec_probe.py` 固定（两步 GET，`productModel` / `software`）。
  故 `HttpFetcher` 的**接口形状不再受阻**；剩下只有「运行期是否联网」与 `ureq` 版本锁点两件事。
