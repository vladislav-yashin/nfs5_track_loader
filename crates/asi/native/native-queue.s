.intel_syntax noprefix
.text

.macro state callback
    pushfd
    pushad
    mov edi,esp
    sub esp,527
    and esp,0xfffffff0
    fxsave [esp]
    call \callback
    fxrstor [esp]
    mov esp,edi
    popad
    popfd
.endm

.globl _RaceQueueHook
_RaceQueueHook:
    state _BeginNativeQueue
    call dword ptr [_nativeRaceRender]
    state _EndNativeQueue
    ret

.macro route label,resume,putid,pass
.globl \label
\label:
    mov edx,[ecx]
    .if \putid
    push edi
    .endif
    pushfd
    pushad
    mov edi,esp
    sub esp,527
    and esp,0xfffffff0
    fxsave [esp]
    push \pass
    push dword ptr [edi+40]
    push dword ptr [edi+36]
    push ecx
    push dword ptr [edx+8]
    call _RouteNativeDraw
    add esp,20
    test eax,eax
    jne .Ldefer\@
    fxrstor [esp]
    mov esp,edi
    popad
    popfd
    push dword ptr [\resume]
    jmp dword ptr [edx+8]
.Ldefer\@:
    fxrstor [esp]
    mov esp,edi
    popad
    popfd
    lea esp,[esp+8]
    jmp dword ptr [\resume]
.endm

route _FirstDrawHook,_nativeFirstResume,0,1
route _SecondDrawHook,_nativeSecondResume,1,2
route _ThirdDrawHook,_nativeThirdResume,1,3
