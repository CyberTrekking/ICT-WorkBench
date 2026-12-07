# 待决问题（M1 执行期）

## Q-1（C-81-2，未解决，阻断 `HttpFetcher`）

- 第 81 轮 C-81-2 要求：写 `HttpFetcher` 之前先跑一次伪造型号负例，确认伪造型号返回**空** `specItems`。
- 现状：`core/fetch` 只落了接口与 `FetchOutcome` 五类，**未写 HTTP 实现**。
- 未做的原因：伪造型号实测需要访问官网参数接口（域名在 `.env.local` 的 `SPEC_API_BASE`，不入库），
  这是联网动作，且需要确认接口的请求形态（GET/POST、参数名）。本轮未擅自发起。
- 解除判据：一次伪造型号请求返回 `{code:0, data:{specItems: []}}` → 继续写 `HttpFetcher`；
  若返回非空 `specItems` → 停手，B 形态的 URL 认定失效，回来重裁。
