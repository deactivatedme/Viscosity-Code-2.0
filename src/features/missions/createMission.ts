import type { HostConnection } from "../../host/connection";
import type { MissionCreateParams } from "../../protocol/generated/MissionCreateParams";
import { confirmMetered, meteredRequest } from "../stack/metered";

export async function createMission(
  host: HostConnection,
  params: MissionCreateParams,
) {
  const confirmed: string[] = [];
  for (;;) {
    try {
      return await host.call("missions.create", {
        ...params,
        confirmMetered: confirmed,
      });
    } catch (error) {
      const request = meteredRequest(error);
      if (!request || confirmed.includes(request.id)) throw error;
      if (!(await confirmMetered(request.message))) return;
      confirmed.push(request.id);
    }
  }
}
