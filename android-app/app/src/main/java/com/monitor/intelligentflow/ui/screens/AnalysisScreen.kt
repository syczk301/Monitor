package com.monitor.intelligentflow.ui.screens

import android.graphics.Bitmap
import android.widget.MediaController
import android.widget.VideoView
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import com.monitor.intelligentflow.data.*
import kotlinx.coroutines.*
import org.json.JSONObject
import java.io.File

private val modes = listOf("关闭","仅检测","检测并抓拍","外观重识别","外观＋人脸")
private data class Confirmation(val title:String,val body:String,val request:JSONObject,val edit:String?=null)
private fun action(name:String) = JSONObject().put("action",name)
private fun person(id:Long, name:String) = if (id==0L) "未分组" else listOf(name,"P$id").filter { it.isNotEmpty() }.joinToString(" · ")
private fun duration(ms:Long) = if(ms<60000) "%.1f 秒".format(ms/1000.0) else "${ms/60000} 分 ${ms/1000%60} 秒"

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun AnalysisScreen(api:MonitorApiService, modifier:Modifier=Modifier) = key(api) {
    var filter by remember { mutableStateOf(AnalysisFilter()) }
    var data by remember { mutableStateOf<AnalysisData?>(null) }
    var error by remember { mutableStateOf("") }
    var locked by remember { mutableStateOf(false) }
    var code by remember { mutableStateOf("") }
    var refresh by remember { mutableIntStateOf(0) }
    var busy by remember { mutableStateOf(false) }
    var confirm by remember { mutableStateOf<Confirmation?>(null) }
    var merge by remember { mutableStateOf<Long?>(null) }
    var zoom by remember { mutableStateOf<Bitmap?>(null) }
    var playing by remember { mutableStateOf<JSONObject?>(null) }
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val list = rememberLazyListState()
    fun navigate(next:AnalysisFilter) {
        data=null
        filter=next
        refresh++
        scope.launch { list.scrollToItem(0) }
    }
    fun failure(e:Exception) {
        if(e is CancellationException) throw e
        if(e is AnalysisAccessRequired){locked=true;data=null;api.analysisCode=""}
        error=when(e) {
            is javax.net.ssl.SSLException -> "安全连接失败，请检查服务器证书和网络"
            is java.io.IOException -> "网络连接中断，请稍后重试"
            else -> e.message ?: "连接失败，请重试"
        }
    }
    LaunchedEffect(filter,refresh,busy,locked,lifecycle) {
        if(busy || locked)return@LaunchedEffect
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while(isActive) {
                try {
                    val next=api.readAnalysis(filter,data?.entries.orEmpty())
                    ensureActive()
                    val last=((next.meta.getInt("count")-1)/12).coerceAtLeast(0)
                    if(filter.page>last){navigate(filter.copy(page=last));break}
                    data=next
                    error=""
                }catch(e:Exception){failure(e)}
                delay(if(filter.directory || filter.day!=0) 12000L else 5000L)
            }
        }
    }
    fun submit(body:JSONObject){
        if(busy)return
        busy=true
        scope.launch {
            try{
                val result=api.analysis(body)
                if(body.getString("action")=="split" && filter.profile!=null)
                    navigate(filter.copy(profile=result.getLong("id"),page=0))
                merge=null
                error=""
            }catch(e:Exception){
                failure(e)
                if(!locked) android.widget.Toast.makeText(context,"操作未确认，请刷新核对。$error",android.widget.Toast.LENGTH_LONG).show()
            } finally{busy=false;refresh++}
        }
    }
    val colors=MaterialTheme.colorScheme
    Column(modifier.fillMaxSize().windowInsetsPadding(WindowInsets.navigationBars).imePadding().padding(horizontal=14.dp)) {
        if(error.isNotEmpty() && !locked) Row(verticalAlignment=Alignment.CenterVertically){
            Text(error,Modifier.weight(1f),color=colors.error)
            TextButton(onClick={refresh++}){Text("重试")}
        }
        if(locked) {
            LazyColumn(verticalArrangement=Arrangement.spacedBy(12.dp)) {
                item {
                    Text("连接智能分析",style=MaterialTheme.typography.titleLarge,fontWeight=FontWeight.Bold)
                    Text("在采集电脑打开 https://127.0.0.1:8000/analysis，点击「远程访问码」。如已更改端口，请使用实际端口。",Modifier.padding(vertical=12.dp))
                    OutlinedTextField(value=code,onValueChange={code=it.trim()},label={Text("远程访问码")},singleLine=true,
                        keyboardOptions=KeyboardOptions(keyboardType=KeyboardType.Password),
                        visualTransformation=PasswordVisualTransformation(),modifier=Modifier.fillMaxWidth())
                    if(error.isNotBlank())Text(error,Modifier.padding(top=8.dp),color=colors.error)
                    Button(onClick={api.analysisCode=code;code="";locked=false;error="";refresh++},
                        enabled=code.isNotBlank(),modifier=Modifier.fillMaxWidth().padding(top=12.dp)){Text("连接")}
                    Text("访问码只在当前连接中使用，电脑客户端重启后需重新获取。",style=MaterialTheme.typography.bodySmall)
                }
            }
        } else {
            if(busy || data==null) LinearProgressIndicator(Modifier.fillMaxWidth())
            data?.let { response ->
                val m=response.meta
                val count=m.getInt("count")
                LazyColumn(state=list,verticalArrangement=Arrangement.spacedBy(10.dp),contentPadding=PaddingValues(bottom=20.dp)) {
                    item("mode"){
                        Surface(color=colors.surface,shape=RoundedCornerShape(18.dp)){
                            Column(Modifier.fillMaxWidth().padding(14.dp)){
                                val status=m.getJSONObject("status")
                                val mode=m.getInt("mode")
                                Row(verticalAlignment=Alignment.CenterVertically){
                                    Text("人物检测",Modifier.weight(1f),style=MaterialTheme.typography.titleMedium,fontWeight=FontWeight.Bold)
                                    Text(if(status.optBoolean("failed")) "暂不可用" else modes.getOrNull(mode)?:"等待连接",color=colors.primary)
                                }
                                if(mode>0) Text(if(status.optString("engine").isBlank()) "等待摄像头或模型启动" else
                                    "画面中 ${status.optInt("people")} 人 · ${status.optString("engine")} · %.1f FPS · %.1f ms".format(status.optDouble("fps"),status.optDouble("ms")),
                                    style=MaterialTheme.typography.bodySmall)
                                FlowRow(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.spacedBy(6.dp)){
                                    modes.forEachIndexed { i,label-> FilterChip(mode==i,{
                                        confirm=Confirmation("切换为「$label」","此操作会同步到采集电脑。"+when(i){
                                            4->"将保存抓拍并自动学习清晰人脸。"
                                            3->"将保存抓拍和外观特征。"
                                            2->"将保存人物抓拍。"
                                            else->"已保存的记录不受影响。"
                                        },action("mode").put("value",i))
                                    },label={Text(label)},enabled=!busy && mode!=i) }
                                }
                                Text("记录保存在采集电脑，保留 7 天或最近 10,000 条。识别结果可能有误。",
                                    color=colors.onSurfaceVariant,style=MaterialTheme.typography.bodySmall)
                            }
                        }
                    }
                    item("nav"){
                        Row(verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(8.dp)){
                            FilterChip(!filter.directory,{merge=null;navigate(AnalysisFilter(day=filter.day))},{Text("出现记录")})
                            FilterChip(filter.directory,{merge=null;navigate(AnalysisFilter(day=filter.day,directory=true))},{Text("人物管理")})
                            Spacer(Modifier.weight(1f))
                            TextButton(onClick={refresh++}){Text("刷新")}
                        }
                        when {
                            filter.directory -> if(merge!=null) Row(verticalAlignment=Alignment.CenterVertically){
                                Text("将 P$merge 合并到另一人物",Modifier.weight(1f))
                                TextButton(onClick={merge=null}){Text("取消合并")}
                            }
                            filter.profile!=null -> Row(verticalAlignment=Alignment.CenterVertically){
                                Text("P${filter.profile} · 全部日期",Modifier.weight(1f))
                                TextButton(onClick={navigate(AnalysisFilter(day=filter.day))}){Text("返回日期")}
                            }
                            else -> Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),verticalAlignment=Alignment.CenterVertically){
                                TextButton(onClick={navigate(AnalysisFilter(day=filter.day+1))},enabled=filter.day<7){Text("前一天")}
                                Text(m.getString("date"),fontWeight=FontWeight.Bold)
                                TextButton(onClick={navigate(AnalysisFilter(day=filter.day-1))},enabled=filter.day>0){Text("后一天")}
                                if(filter.day>0)TextButton(onClick={navigate(AnalysisFilter())}){Text("今天")}
                            }
                        }
                        Pager(count,filter.page,when {filter.directory->"位人物";filter.profile!=null->"条记录";else->"组记录"}){
                            navigate(filter.copy(page=it,expanded=null,detail=0))
                        }
                    }
                    if(count==0)item { Text(if(filter.directory)"暂无已分组人物" else "暂无人物出现记录",Modifier.padding(22.dp)) }
                    items(response.entries,key={it.fields.getLong("id")}) { row ->
                        val e=row.fields
                        val id=e.getLong("id")
                        val profile=if(filter.directory)id else e.getLong("profile")
                        val name=e.optString("name")
                        val title=person(profile,name)
                        val group=e.optJSONObject("group")
                        val grouped=group!=null
                        val open=grouped && !group!!.isNull("detail")
                        val visits=e.optInt("visits")
                        Column(verticalArrangement=Arrangement.spacedBy(6.dp)){
                            if(group!=null){
                                Surface(shape=RoundedCornerShape(16.dp),color=colors.primaryContainer){
                                    Column(Modifier.fillMaxWidth().padding(12.dp)){
                                        Row(verticalAlignment=Alignment.CenterVertically){
                                            if(!open)Thumb(row){zoom=it}
                                            Column(Modifier.weight(1f)){
                                                Text(title,fontWeight=FontWeight.Bold)
                                                Text("${group.getString("first")} – ${group.getString("last")}",style=MaterialTheme.typography.bodySmall)
                                                Text("累计 "+duration(group.getLong("duration")),style=MaterialTheme.typography.bodySmall)
                                            }
                                            TextButton(onClick={filter=filter.copy(expanded=if(open)null else profile,detail=0)}){
                                                Text(if(open)"收起" else "展开 ${group.getInt("count")} 条")
                                            }
                                        }
                                        if(open&&group.getInt("count")>12)Pager(group.getInt("count"),group.getInt("detail"),"条"){
                                            filter=filter.copy(expanded=profile,detail=it)
                                        }
                                    }
                                }
                            }
                            if(!grouped || open)Surface(shape=RoundedCornerShape(16.dp),color=colors.surface){
                                Column(Modifier.fillMaxWidth().padding(12.dp)){
                                    Row(verticalAlignment=Alignment.CenterVertically){
                                        Thumb(row){zoom=it}
                                        Column(Modifier.weight(1f)){
                                            Text(if(filter.directory)title else "$title  ·  #$id",fontWeight=FontWeight.Bold)
                                            if(filter.directory){
                                                Text("$visits 条记录")
                                                Text("最近 "+e.optString("last"),style=MaterialTheme.typography.bodySmall)
                                            }else{
                                                Text(e.getString("start")+" – "+e.getString("end"),style=MaterialTheme.typography.bodySmall)
                                                Text(duration(e.getLong("duration"))+" · 检测 %.0f%%".format(e.optDouble("score")*100),style=MaterialTheme.typography.bodySmall)
                                                val match=when {
                                                    e.optBoolean("manual")->"手动分组"
                                                    !e.isNull("face")->if(e.optDouble("face")>0)"人脸匹配 %.2f".format(e.optDouble("face")) else "已学习人脸"
                                                    e.optDouble("similarity")>0->"外观匹配 %.2f".format(e.optDouble("similarity"))
                                                    else->""
                                                }
                                                if(match.isNotEmpty()||e.optBoolean("active"))Text(match+if(e.optBoolean("active"))"  画面中" else "",style=MaterialTheme.typography.labelMedium,color=colors.primary)
                                            }
                                        }
                                    }
                                    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),verticalAlignment=Alignment.CenterVertically){
                                        if(filter.directory){
                                            if(merge==null){
                                                TextButton(onClick={confirm=Confirmation("备注姓名 · P$id","留空可清除姓名，最多 32 个字符。",action("name").put("id",id),name)}){Text("备注姓名")}
                                                TextButton(onClick={merge=id}){Text("合并")}
                                                TextButton(onClick={navigate(AnalysisFilter(day=filter.day,profile=id))}){Text("查看事件")}
                                            }else if(merge!=id)TextButton(onClick={
                                                confirm=Confirmation("合并人物","将 P$merge 的全部事件归入 $title，保留目标编号及其姓名。",
                                                    action("merge").put("source",merge).put("target",id))
                                            }){Text("合并到此人")}
                                        }else{
                                            if(!e.isNull("clip"))TextButton(onClick={playing=e}){Text("回放")}
                                            else Text(if(e.optBoolean("recorded"))"未封存或已移除" else "未录像",style=MaterialTheme.typography.bodySmall)
                                            if(profile>0&&filter.profile==null)TextButton(onClick={navigate(AnalysisFilter(day=filter.day,profile=profile))}){Text("同组 $visits 条")}
                                            if(profile==0L||visits>1)TextButton(onClick={
                                                confirm=Confirmation("独立建档","事件 #$id 将获得新的人物编号，保留抓拍和录像关联。",action("split").put("event",id).put("source",profile))
                                            }){Text(if(profile==0L)"建档" else "拆分")}
                                            TextButton(onClick={confirm=Confirmation("删除事件 #$id","将永久删除此事件、抓拍和特征，原始录像不受影响。",action("delete").put("event",id))}){Text("删除",color=colors.error)}
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    confirm?.let { op ->
        var name by remember(op){mutableStateOf(op.edit.orEmpty())}
        AlertDialog(onDismissRequest={confirm=null},title={Text(op.title)},text={
            Column{Text(op.body);if(op.edit!=null)OutlinedTextField(value=name,onValueChange={if(it.length<=32)name=it},singleLine=true)}
        },dismissButton={TextButton(onClick={confirm=null}){Text("取消")}},
            confirmButton={TextButton(onClick={if(op.edit!=null)op.request.put("name",name);confirm=null;submit(op.request)}){Text("确认")}})
    }
    zoom?.let { image ->Dialog(onDismissRequest={zoom=null}){
        Image(image.asImageBitmap(),"抓拍大图",Modifier.fillMaxWidth().heightIn(max=480.dp).clickable{zoom=null})
    }}
    playing?.let { event->EventVideo(api,event){playing=null} }
}

@Composable
private fun Pager(count:Int,page:Int,unit:String,onPage:(Int)->Unit){
    Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically){
        Text("$count $unit",Modifier.weight(1f),style=MaterialTheme.typography.bodyMedium)
        if(count>12){
            TextButton(onClick={onPage(page-1)},enabled=page>0){Text("上一页")}
            Text("${page+1}/${(count+11)/12}")
            TextButton(onClick={onPage(page+1)},enabled=(page+1)*12<count){Text("下一页")}
        }
    }
}
@Composable
private fun Thumb(row:AnalysisRow, click:(Bitmap)->Unit){
    Box(Modifier.padding(end=10.dp).size(58.dp,76.dp).clip(RoundedCornerShape(10.dp)).background(MaterialTheme.colorScheme.background),contentAlignment=Alignment.Center){
        if(row.photo!=null)Image(row.photo.asImageBitmap(),"抓拍",Modifier.fillMaxSize().clickable{click(row.photo)})
        else Text("无抓拍",style=MaterialTheme.typography.labelSmall)
    }
}

@Composable
private fun EventVideo(api:MonitorApiService,event:JSONObject,close:()->Unit){
    val cache=LocalContext.current.cacheDir
    var file by remember { mutableStateOf<File?>(null) }
    var error by remember { mutableStateOf("") }
    var video by remember { mutableStateOf<VideoView?>(null) }
    LaunchedEffect(api,event){
        try { file=api.downloadRecording(event.getString("clip"),cache) }
        catch(e:CancellationException){throw e}
        catch(e:Exception){error=e.message?:"无法读取录像"}
    }
    DisposableEffect(Unit){onDispose{video?.stopPlayback();file?.delete()}}
    Dialog(onDismissRequest=close){
        Surface(shape=RoundedCornerShape(16.dp)){
            Column(Modifier.padding(14.dp)){
                Text("事件回放 · "+event.getString("start"))
                if(error.isNotEmpty())Text(error,color=MaterialTheme.colorScheme.error)
                else if(file==null){LinearProgressIndicator(Modifier.fillMaxWidth());Text("正在缓存录像…")}
                else AndroidView(factory={ctx->
                    VideoView(ctx).also { v->
                        video=v
                        v.setMediaController(MediaController(ctx).apply{setAnchorView(v)})
                        v.setOnPreparedListener { v.seekTo((event.optDouble("offset",0.0)*1000).toInt());v.start() }
                        v.setOnErrorListener { _,_,_->error="此录像无法播放";true }
                        v.setVideoPath(file!!.absolutePath)
                    }
                },modifier=Modifier.fillMaxWidth().aspectRatio(16f/9))
                TextButton(onClick=close){Text("关闭")}
            }
        }
    }
}
