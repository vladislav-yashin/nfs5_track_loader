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
    .if \pass == 1
    # Once this view was composited, TryGpuTrack returns true for precisely
    # these first-pass static descriptors. No calls, FP or SIMD on this path.
    # FS:0x18 is NtCurrentTeb() on Win32. The owner disarms before reentry,
    # end of queue and any changes to the immutable membership bitmap.
    mov eax,dword ptr fs:[0x18]
    cmp eax,dword ptr [_nativeFastTeb]
    jne .Lroute\@
    cmp dword ptr [edx+8],0x450ca0
    jne .Lroute\@
    mov eax,[esp+40]
    test eax,eax
    jz .Lroute\@
    mov eax,[eax]
    sub eax,dword ptr [_nativeFastBase]
    jc .Lroute\@
    cmp eax,dword ptr [_nativeFastSize]
    jae .Lroute\@
    test eax,15
    jnz .Lroute\@
    shr eax,4
    mov ebx,dword ptr [_nativeFastBits]
    bt dword ptr [ebx],eax
    jnc .Lroute\@
    inc dword ptr [_nativeFastHits]
    jmp .Lskip\@
.Lroute\@:
    .endif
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
.Lskip\@:
    popad
    popfd
    lea esp,[esp+8]
    jmp dword ptr [\resume]
.endm

route _FirstDrawHook,_nativeFirstResume,0,1
route _SecondDrawHook,_nativeSecondResume,1,2
route _ThirdDrawHook,_nativeThirdResume,1,3
