! SPDX-License-Identifier: GPL-3.0-or-later
! File-only FT8/FT4 adapter for WS 3.2.0 build 260924.
! Retains the normal disk-file pass schedule and callback formats from
! WS lib/jt9.f90 and lib/decoder.f90 (GPL-3.0-or-later).
program jt9
  use iso_c_binding, only: c_int, c_null_char
  use iso_fortran_env, only: int8, int16
  use fftw3
  use readwav
  use ft8_decode, only: ft8_decoder
  use ft4_decode, only: ft4_decoder
  use prog_args
  use packjt77, only: tdigi_bits, tdigi_payload
  implicit none

  type(ft8_decoder) :: ft8
  type(ft4_decoder) :: ft4
  type(wav_header) :: wav
  integer(int16) :: samples(180000), wave(180000)
  complex :: cleanup(1)
  character(500) :: arg, filename
  character(600) :: wisdom
  character(12) :: mycall='K1ABC', hiscall='W9XYZ'
  character(6) :: hisgrid='EN37'
  character(1) :: opt
  integer :: argc, i, mode, depth, low, high, rx, progress, pass, n, nutc
  integer :: decoded, ios, suffix, npatience, nthreads
  integer(c_int) :: rc
  real :: period
  logical :: try_a8, newdat
  logical(kind=1) :: diskdat
  common/patience/npatience,nthreads

  argc=command_argument_count()
  if(argc>0) then
     call get_command_argument(1,arg)
     if(arg=='--tdigi-tx-wave') then
        call tx_wave(argc)
        stop
     endif
  endif
  call get_environment_variable('TDIGI_PAYLOAD77',arg)
  tdigi_bits=arg=='1'
  mode=0
  period=0.
  depth=1
  low=200
  high=4000
  rx=1500
  progress=0
  npatience=1
  nthreads=1
  diskdat=.true.
  i=1
  do while(i<=argc)
     call get_command_argument(i,arg)
     if(arg=='--help'.or.arg=='-h') then
        print '(a)', 'Usage: jt9 -8|-5 [-p period] [-d depth] [-w patience] [-m threads] [-a dir] [-t dir] slot.wav'
        stop
     endif
     if(arg(1:1)/='-') exit
     select case(arg)
     case('-8')
        mode=8
     case('-5')
        mode=5
     case('-q')
        lquiet=.true.
     case('-p','-d','-w','-m','-a','-t','-L','-H','-f','-Q','-c','-x','-g')
        opt=arg(2:2)
        i=i+1
        if(i>argc) error stop 'Missing option argument'
        call get_command_argument(i,arg)
        select case(opt)
        case('p')
           read(arg,*) period
        case('d')
           read(arg,*) depth
        case('w')
           read(arg,*) npatience
        case('m')
           read(arg,*) nthreads
        case('a')
           data_dir=arg
        case('t')
           temp_dir=arg
        case('L')
           read(arg,*) low
        case('H')
           read(arg,*) high
        case('f')
           read(arg,*) rx
        case('Q')
           read(arg,*) progress
        case('c')
           mycall=arg
        case('x')
           hiscall=arg
        case('g')
           hisgrid=arg
        end select
     case default
        error stop 'Unsupported decoder option'
     end select
     i=i+1
  enddo
  if(i>argc.or.mode==0) error stop 'FT8 (-8) or FT4 (-5) and WAV file required'
  if(period==0.) then
     if(mode==8) period=15.
     if(mode==5) period=7.5
  endif
  if(mode==5.and.period==7.) period=7.5
  if((mode==8.and.period/=15.).or.(mode==5.and.period/=7.5)) error stop 'Invalid period'
  if(depth<1.or.depth>3.or.npatience<0.or.npatience>4.or.nthreads<1.or. &
       progress<0.or.progress>5.or.low<0.or.high<=low.or.high>5000) error stop 'Invalid decoder option'
  if(mycall=='b') mycall=''
  if(hiscall=='b') then
     hiscall=''
     hisgrid=''
  endif

  rc=fftwf_init_threads()
  if(rc==0) error stop 'FFTW thread initialization failed'
  call fftwf_plan_with_nthreads(1)
  wisdom=trim(data_dir)//'/jt9_wisdom.dat'//c_null_char
  rc=fftwf_import_wisdom_from_filename(wisdom)

  do while(i<=argc)
     call get_command_argument(i,filename)
     call wav%read(trim(filename))
     if(wav%audio_format%sample_rate/=12000.or.wav%audio_format%num_channels/=1.or. &
          wav%audio_format%bits_per_sample/=16.or.wav%audio_format%audio_format/=1) error stop 'Expected mono PCM16 12 kHz WAV'
     samples=0
     ! WS disk driver reads whole 3456-sample blocks; the FT4 kernel expects
     ! the unused tail zero-filled, including on a 7.5-second input file.
     n=merge(179712,72576,mode==8)
     n=min(n,(wav%data_size/2/3456)*3456)
     if(n>0) read(wav%lun) samples(1:n)
     close(wav%lun)
     suffix=len_trim(filename)-3
     nutc=0
     if(suffix>6) then
        if(filename(suffix-5:suffix-5)=='_') then
           read(filename(suffix-4:suffix-1),*,iostat=ios) nutc
        else
           read(filename(suffix-6:suffix-1),*,iostat=ios) nutc
        endif
        if(ios/=0) nutc=0
     endif

     decoded=0
     try_a8=.true.
     if(sqrt(dot_product(real(samples),real(samples))/180000.)>=0.5) then
        if(mode==8) then
           do pass=41,50
              if(pass/=41.and.pass/=47.and.pass/=50) cycle
              wave=0
              n=pass*3456
              wave(1:n)=samples(1:n)
              newdat=.true.
              call ft8%decode(ft8_row,wave,progress,rx,0,newdat,nutc,low,high, &
                   pass,depth,0.,0,.false.,.true.,try_a8,.false.,75,mycall,hiscall,hisgrid,diskdat)
           enddo
        else
           call ft4%decode(ft4_row,samples,nutc,progress,rx,low,high,depth,.false.,0,mycall,hiscall,7.5)
        endif
     endif
     if(.not.lquiet) write(*,'(a,2i4,i9)') '<DecodeFinished>',0,decoded,0
     flush(6)
     i=i+1
  enddo

  rc=fftwf_export_wisdom_to_filename(wisdom)
  call four2a(cleanup,-1,1,1,1)
  call fftwf_cleanup_threads()
  call fftwf_cleanup()

contains
  subroutine tx_wave(nargs)
    integer, intent(in) :: nargs
    integer :: txmode, txsym, txlen, txrate, rc, unit, i3, n3, ichk
    integer :: tones(103)
    integer(int8) :: bits(77)
    integer(int16), allocatable :: pcm(:)
    real, allocatable :: signal(:)
    complex :: unused(1)
    real :: freq, level
    character(37) :: message, sent
    character(500) :: value, output

    if(nargs/=6) error stop 'Invalid transmit encoder arguments'
    call get_command_argument(2,value)
    read(value,*,iostat=rc) txmode
    if(rc/=0.or.(txmode/=8.and.txmode/=4)) error stop 'Invalid transmit mode'
    call get_command_argument(3,message,status=rc)
    if(rc/=0.or.len_trim(message)==0) error stop 'Invalid transmit message'
    call get_command_argument(4,value)
    read(value,*,iostat=rc) freq
    if(rc/=0) error stop 'Invalid transmit frequency'
    if(.not.(freq>=100..and.freq<=3000.)) error stop 'Invalid transmit frequency'
    call get_command_argument(5,value)
    read(value,*,iostat=rc) level
    if(rc/=0) error stop 'Invalid transmit level'
    if(.not.(level>0..and.level<=1.)) error stop 'Invalid transmit level'
    call get_command_argument(6,output,status=rc)
    if(rc/=0.or.len_trim(output)==0) error stop 'Invalid transmit output'

    txrate=12000
    if(txmode==8) then
       txsym=79
       txlen=txsym*1920
       call genft8(message,i3,n3,sent,bits,tones)
    else
       txsym=103
       txlen=(txsym+2)*576
       ichk=0
       call genft4(message,ichk,sent,bits,tones)
    endif
    if(trim(sent)/=trim(message)) error stop 'Message cannot be encoded without changes'
    allocate(signal(txlen),pcm(txlen))
    if(txmode==8) then
       call gen_ft8wave(tones,txsym,1920,2.0,real(txrate),freq,unused,signal,0,txlen)
    else
       call gen_ft4wave(tones,txsym,576,real(txrate),freq,unused,signal,0,txlen)
    endif
    pcm=nint(max(-1.,min(1.,signal))*level*32767.)
    open(newunit=unit,file=trim(output),access='stream',form='unformatted', &
         status='replace',action='write',iostat=rc)
    if(rc/=0) error stop 'Cannot open transmit output'
    write(unit,iostat=rc) pcm
    if(rc/=0) error stop 'Cannot write transmit output'
    close(unit,iostat=rc)
    if(rc/=0) error stop 'Cannot close transmit output'
  end subroutine

  subroutine ft8_row(this,sync,snr,dt,freq,message,nap,qual)
    class(ft8_decoder), intent(inout) :: this
    integer, intent(in) :: snr,nap
    real, intent(in) :: sync,dt,freq,qual
    character(37), intent(in) :: message
    if(abs(freq-rx)<3.) try_a8=.false.
    call row('~',snr,dt,freq,message,nap,qual)
  end subroutine

  subroutine ft4_row(this,sync,snr,dt,freq,message,nap,qual)
    class(ft4_decoder), intent(inout) :: this
    integer, intent(in) :: snr,nap
    real, intent(in) :: sync,dt,freq,qual
    character(37), intent(in) :: message
    call row('+',snr,dt,freq,message,nap,qual)
  end subroutine

  subroutine row(marker,snr,dt,freq,message,nap,qual)
    character(1), intent(in) :: marker
    integer, intent(in) :: snr,nap
    real, intent(in) :: dt,freq,qual
    character(37), intent(in) :: message
    character(37) :: text
    character(2) :: annot
    text=message
    annot='  '
    if(nap/=0) then
       write(annot,'(a1,i1)') 'a',nap
       if(qual<0.17) text(37:37)='?'
    endif
    ! AP passes 7 and 8 synthesize text without a corresponding unpack77.
    if(tdigi_bits.and.nap<7) then
       write(*,'(i6.6,i4,f5.1,i5,1x,a1,2x,a37,1x,a2,1x,a77)') nutc,snr,dt,nint(freq),marker,text,annot,tdigi_payload
    else
       write(*,'(i6.6,i4,f5.1,i5,1x,a1,2x,a37,1x,a2)') nutc,snr,dt,nint(freq),marker,text,annot
    endif
    flush(6)
    decoded=decoded+1
  end subroutine
end program
