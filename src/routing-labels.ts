import { tr } from "./i18n";
export function routingReason(reason: string): string {
  return (
    (
      {
        thread_unidentified: tr`缺少可靠线程标识，按普通队列`,
        new_thread: tr`识别为新线程`,
        existing_thread: tr`维持原供应商`,
        model_detour_owner_preserved: tr`模型绕行，线程归属保持`,
        compaction_window_mismatch: tr`压缩窗口未匹配，维持原供应商`,
        cursor_pinned: tr`响应游标固定原供应商`,
        no_eligible_receiver: tr`接收方暂不可用，维持原供应商`,
        receiver_capacity_full: tr`接管名额已满，原供应商继续`,
        boundary_in_flight: tr`其他请求正在接管`,
        compaction_window_missing: tr`未携带压缩窗口，维持原供应商`,
        compaction_handoff: tr`已尝试压缩后接管`,
        boundary_not_observed: tr`未观察到可用压缩边界`,
        boundary_consumed: tr`压缩窗口已消费，维持原供应商`,
        auxiliary: tr`预热请求，不建立线程归属`,
        compaction_takeover: tr`压缩请求由指定供应商承接`,
        auxiliary_takeover: tr`辅助请求由指定供应商承接`,
        web_search_takeover: tr`网络搜索请求由指定供应商承接`,
        web_fetch_takeover: tr`网页抓取请求由指定供应商承接`,
        ordinary_queue: tr`按普通队列建立归属`,
        first_turn_unconfirmed: tr`首轮证据不足，按普通队列`,
        new_thread_capacity_full: tr`新线程接收方并发已满`,
        new_thread_model_denied: tr`新线程接收方的白名单不匹配`,
        new_thread_model_cooling: tr`新线程接收方的当前模型正在冷却`,
        new_thread_provider_unavailable: tr`新线程接收方当前不可用`,
        new_thread_queue_waiting: tr`新线程接收方已有等待请求`,
      } as Record<string, string>
    )[reason] ?? tr`调度原因未记录`
  );
}
export function routingInput(value: string): string {
  return (
    (
      {
        first_turn: tr`已确认首轮输入`,
        history: tr`包含历史消息或工具结果`,
        response_cursor: tr`包含响应游标`,
        compaction: tr`包含压缩边界或触发标记`,
        warmup: tr`预热或空输入`,
        missing_input: tr`缺少输入字段`,
        unknown_structure: tr`输入结构无法识别`,
        metadata_unavailable: tr`请求元数据无法读取`,
      } as Record<string, string>
    )[value] ?? tr`未记录`
  );
}
export function routingRestriction(value: string): string {
  return (
    (
      {
        model_mismatch: tr`模型白名单不匹配`,
        model_cooling: tr`当前模型正在冷却`,
        provider_unavailable: tr`供应商健康状态不可用`,
        capacity_full: tr`并发名额已满`,
        queue_waiting: tr`已有请求排队等待`,
      } as Record<string, string>
    )[value] ?? tr`未记录`
  );
}

export function routingIdentity(value: string): string {
  return (
    (
      {
        reliable: tr`可靠线程标识`,
        legacy_session: tr`旧式 session 回退`,
        missing: tr`缺少线程标识`,
        conflict: tr`线程标识冲突或无效`,
      } as Record<string, string>
    )[value] ?? tr`线程身份未确认`
  );
}
export function routingBoundary(value: string): string {
  return (
    (
      {
        not_observed: tr`未观察到边界`,
        fresh: tr`新鲜边界`,
        claimed: tr`边界领取中`,
        consumed: tr`边界已消费`,
        mismatch: tr`边界匹配失败`,
      } as Record<string, string>
    )[value] ?? tr`边界状态未确认`
  );
}
export function routingOutcome(value: string): string {
  return (
    (
      {
        attempted: tr`已尝试，尚未确认归属保存`,
        owner_preserved: tr`维持线程归属`,
        window_consumed: tr`真实生成已交付，旧窗口失效`,
        window_released: tr`未输出，已释放并保存压缩机会`,
        boundary_registered: tr`新压缩窗口已保存`,
        ownership_saved: tr`归属已保存`,
        save_failed: tr`归属保存失败`,
        failed: tr`请求未成功完成`,
      } as Record<string, string>
    )[value] ?? tr`路由结果未确认`
  );
}
export function routingFailure(value: string): string {
  return (
    (
      {
        rate_limit: tr`临时限流`,
        account_rejected: tr`明确额度或账号拒绝`,
        model_unavailable: tr`模型不可用`,
        upstream_service: tr`上游服务故障`,
        transport: tr`传输故障`,
        protocol: tr`协议错误`,
      } as Record<string, string>
    )[value] ?? tr`故障原因未确认`
  );
}
