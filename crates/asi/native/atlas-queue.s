.intel_syntax noprefix
.text
.globl _ObserveGatherHook
_ObserveGatherHook:
    pushfd
    cmp dword ptr [_worldProbeDone],0
    jne GatherContinue
    pushad
    mov edx,[ebp+8]
    mov ecx,[0x69e0d4]
    test edx,edx
    je GatherRestore
    test ecx,ecx
    je GatherRestore
    mov edx,[edx+4]
    mov ecx,[ecx+4]
    mov edi,esp
    sub esp,527
    and esp,0xfffffff0
    fxsave [esp]
    push ebp
    push esi
    push dword ptr [ebp-0xc]
    push ecx
    push edx
    push dword ptr [ebp-8]
    call _ObserveGather
    add esp,24
    fxrstor [esp]
    mov esp,edi
GatherRestore:
    popad
GatherContinue:
    popfd
    lea eax,[eax+edx*8]
    shr esi,4
    jmp dword ptr [_gatherResume]

.globl _ObserveSubmitHook
_ObserveSubmitHook:
    pushfd
    cmp dword ptr [_worldProbePending],0
    je SubmitTail
    pushad
    mov edi,esp
    sub esp,527
    and esp,0xfffffff0
    fxsave [esp]
    push ebx
    push dword ptr [edi+48]
    push dword ptr [edi+44]
    push dword ptr [edi+40]
    call _ObserveSubmit
    add esp,16
    fxrstor [esp]
    mov esp,edi
    popad
SubmitTail:
    popfd
    jmp dword ptr [0x6bd9ac]
