import { useEffect, useRef } from "react";
import type { AgentPlan } from "@openaide/app-shell-contracts";
import { resetAgentPlanDisclosure } from "./AgentPlan";

/**
 * Resets the Plan disclosure state when the visible Chat has no Plan, and opens the Plan drawer
 * when a Plan appears while this Task is on screen (not for one already present when it opened).
 */
export function usePlanDrawerAnnouncement(
  plan: AgentPlan | undefined,
  taskId: string,
  onPlanDrawerOpenChange?: (open: boolean) => void,
) {
  const seenPlanForTask = useRef({ hasPlan: Boolean(plan), taskId });
  useEffect(() => {
    if (!plan) {
      resetAgentPlanDisclosure(taskId);
      resetAgentPlanDisclosure(`${taskId}:column`);
      resetAgentPlanDisclosure(`${taskId}:drawer`);
    }
  }, [plan, taskId]);
  useEffect(() => {
    const seen = seenPlanForTask.current;
    const hasPlan = Boolean(plan);
    if (seen.taskId !== taskId) {
      seen.taskId = taskId;
      seen.hasPlan = hasPlan;
      return;
    }
    if (hasPlan && !seen.hasPlan) onPlanDrawerOpenChange?.(true);
    seen.hasPlan = hasPlan;
  }, [onPlanDrawerOpenChange, plan, taskId]);
}
