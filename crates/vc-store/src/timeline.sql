WITH
agent AS (
 SELECT s.id AS session_id,s.mission_id,s.workspace_id,e.seq,e.ts,e.kind,e.payload_json AS data
 FROM agent_events e JOIN agent_sessions s ON s.id=e.session_id
 WHERE (?1 IS NULL OR s.workspace_id=?1) AND (?2 IS NULL OR s.id=?2) AND (?3 IS NULL OR s.mission_id=?3)
), mission AS (
 SELECT m.id,m.workspace_id,l.seq,l.ts,l.task_key,l.kind,l.message,m.options_json
 FROM mission_log l JOIN missions m ON m.id=l.mission_id
 WHERE (?1 IS NULL OR m.workspace_id=?1) AND ?2 IS NULL AND (?3 IS NULL OR m.id=?3)
), rows(id,ts,kind,title,detail,session_id,mission_id,task_key,path,checkpoint_id,workspace_id) AS (
 SELECT 'agent:'||a.session_id||':'||a.seq,a.ts,
 CASE a.kind WHEN 'userMessage' THEN 'message' WHEN 'assistantMessage' THEN 'message'
 WHEN 'toolStarted' THEN 'tool' WHEN 'error' THEN 'error' ELSE 'permission' END,
 CASE a.kind
 WHEN 'userMessage' THEN substr(a.data->>'$.text',1,instr((a.data->>'$.text')||char(10),char(10))-1)
 WHEN 'assistantMessage' THEN substr(a.data->>'$.text',1,instr((a.data->>'$.text')||char(10),char(10))-1)
 WHEN 'error' THEN a.data->>'$.message'
 WHEN 'permissionResolved' THEN 'Permission '||coalesce(a.data->>'$.decision','resolved')
 ELSE coalesce(a.data->>'$.title',a.data->>'$.name','Tool request') END,
 CASE WHEN a.kind IN ('userMessage','assistantMessage') THEN a.data->>'$.text'
      WHEN a.kind='permissionResolved' THEN a.data->>'$.requestId'
      ELSE coalesce(a.data->>'$.code',a.data->>'$.name',a.data->>'$.toolName') END,
 a.session_id,a.mission_id,NULL,NULL,
 (SELECT ct.checkpoint_id FROM checkpoint_turns ct WHERE ct.session_id=a.session_id AND ct.turn_seq=a.seq),a.workspace_id
 FROM agent a WHERE a.kind IN ('userMessage','assistantMessage','toolStarted','permissionRequested','permissionResolved','error')
 UNION ALL
 SELECT 'command:'||a.session_id||':'||a.seq,a.ts,'command',coalesce(a.data->>'$.title',a.data->>'$.name'),
 (SELECT f.data->>'$.status' FROM agent f WHERE f.session_id=a.session_id AND f.seq>a.seq
   AND f.kind='toolFinished' AND f.data->>'$.toolCallId'=a.data->>'$.toolCallId' ORDER BY f.seq LIMIT 1),
 a.session_id,a.mission_id,NULL,NULL,NULL,a.workspace_id
 FROM agent a WHERE a.kind='toolStarted' AND lower(a.data->>'$.name') IN
 ('bash','shell','terminal','exec','exec_command','command_execution','run_terminal_command','run_command')
 UNION ALL
 SELECT 'file:'||a.session_id||':'||a.seq||':'||f.key,a.ts,'file_change',f.value->>'$.path',
 f.value->>'$.kind',a.session_id,a.mission_id,NULL,f.value->>'$.path',NULL,a.workspace_id
 FROM agent a JOIN json_each(a.data,'$.fileChanges') f WHERE a.kind='toolFinished' AND f.value->>'$.path' IS NOT NULL
 UNION ALL
 SELECT 'mission:'||id||':'||seq,ts,
 CASE WHEN instr(kind,'approval')>0 OR instr(kind,'approved')>0 THEN 'approval'
      WHEN kind='validation_result' THEN 'test' ELSE 'mission' END,
 message,kind,NULL,id,task_key,NULL,NULL,workspace_id
 FROM mission
 UNION ALL
 SELECT 'validation:'||id||':'||seq,ts,'command',
 coalesce((SELECT group_concat(value,' ') FROM json_each(mission.options_json,'$.validation.argv')),'Validation command'),
 message,NULL,id,task_key,NULL,NULL,workspace_id
 FROM mission WHERE kind='validation_result'
 UNION ALL
 SELECT 'handoff:'||h.id||':'||s.id,h.created_at,'handoff','Handoff '||src.adapter_id||' → '||dst.adapter_id,
 h.initiator,s.id,s.mission_id,NULL,NULL,NULL,s.workspace_id
 FROM handoffs h JOIN agent_sessions src ON src.id=h.source_session_id
 JOIN agent_sessions dst ON dst.id=h.target_session_id
 JOIN agent_sessions s ON s.id IN (h.source_session_id,h.target_session_id)
 WHERE (?1 IS NULL OR s.workspace_id=?1) AND (?2 IS NULL OR s.id=?2) AND (?3 IS NULL OR s.mission_id=?3)
 AND (?2 IS NOT NULL OR ?3 IS NOT NULL OR s.id=h.source_session_id)
 UNION ALL
 SELECT 'checkpoint:'||c.id,c.created_at,'checkpoint',coalesce(c.name,
 CASE c.reason WHEN 'before_agent_turn' THEN 'Before agent turn' WHEN 'before_restore' THEN 'Before restore'
 WHEN 'before_merge' THEN 'Before merge' ELSE 'Manual checkpoint' END),
 coalesce(c.note,cast(c.files AS TEXT)||' files'),c.session_id,c.mission_id,NULL,NULL,c.id,c.workspace_id
 FROM checkpoints c WHERE (?1 IS NULL OR c.workspace_id=?1)
 AND (?2 IS NULL OR c.session_id=?2 OR EXISTS(SELECT 1 FROM checkpoint_turns t WHERE t.checkpoint_id=c.id AND t.session_id=?2))
 AND (?3 IS NULL OR c.mission_id=?3)
)
SELECT id,ts,kind,title,detail,session_id,mission_id,task_key,path,checkpoint_id,workspace_id
FROM rows
WHERE (?4 IS NULL OR kind IN (SELECT value FROM json_each(?4)))
AND (?5 IS NULL OR instr(lower(title||char(10)||coalesce(detail,'')),lower(?5))>0)
AND (?6 IS NULL OR ts<?6 OR (ts=?6 AND ?7 IS NOT NULL AND id<?7))
ORDER BY ts DESC,id DESC LIMIT ?8
