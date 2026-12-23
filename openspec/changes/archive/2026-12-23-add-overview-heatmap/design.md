# Design

## Context

Overview 需要一份稳定的 53 周数据模型，屏幕与 Token 数据来自独立服务，ActivityWatch 的历史访问必须避免 371 次串行 HTTP 请求。现有 `/api/bar` 依赖单日快路径，新的缓存不能共享其状态或增加延迟。

## Decisions

1. 网格始终覆盖 anchor week Sunday 往前 370 天，严格按日期升序存储。Year 聚合覆盖网格到 `min(anchor week Sunday, today)`，Month 聚合覆盖 anchor 日所在自然月的第一天到最后一天。
2. AW 历史缓存只写日期到活动秒数的 JSON 映射。缓存键由 AW URL、window bucket 和 AFK bucket 的 FNV-1a 64 位摘要组成，临时文件写入后 rename。
3. 缺失的过去日期通过一个 AW query 的多个 timeperiods 批量获取，bucket `created` 日期作为回填下界。今天始终实时计算，未来日期保持 0。
4. `DashboardService::load_overview_heatmap` 使用 `std::thread::scope` 并行请求 AW 与 Token 年历史，再由纯领域构造器计算聚合。
5. Token ramp 使用 card 到 blue 的 6/28/52/76/100 百分比混合。Lagoon 的 cyan accent 触发 emerald 目标色。

## Risks

- AW 离线时只能返回已有日期缓存，摘要的 `available` 反映实际可用来源。
- 月份视图仍返回完整 371 天网格，前端自行选择显示范围，避免不同模式改变 API 形状。
- 主题 CSS 生成和 Native theme helper 使用相同混合参数，需由跨主题测试覆盖。
